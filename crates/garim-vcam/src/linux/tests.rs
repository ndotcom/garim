// SPDX-License-Identifier: GPL-3.0-or-later
//! The transport on scripted nodes: every `errno` reading of the take, the
//! outcomes of a send, the usage event, the log, and zero allocations per
//! send. The device itself is exercised by `tests/loopback.rs` in the Linux
//! test guest.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use garim_core::test_support::{fake_plan, fixed_generation};
use garim_core::{
    CaptureTime, Cover, CoverInput, CoverPlan, FrameBuffer, FrameMut, FrameSize, OutputFrame,
    OutputLoan, PixelFormat, PolicyConfig, PolicyOutput, Published, StageError, compose,
};

use super::device::{
    Capabilities, Errno, Event, ModuleVersion, Node, NodeNumbers, Nodes, PixFormat, RealNodes,
    field_is, image_fits, name_matches, video_number,
};
use super::sys::{
    CID_KEEP_FORMAT, CID_SUSTAIN_FRAMERATE, CID_TIMEOUT, CID_TIMEOUT_IMAGE_IO, USAGE_UBUNTU,
    USAGE_UPSTREAM,
};
use super::take::{ASKED, LABEL};
use super::{Camera, FATAL, LoopbackCamera, RETRY, State, WAIT_FOR_DEVICE, system_camera};
use crate::camera::{ReaderCount, SendOutcome, SessionState, VirtualCamera, Written};
use crate::yuyv::{self, HEIGHT, WIDTH, YUYV_LEN};

const RESTART: StageError = StageError {
    stage: garim_core::Stage::Output,
    recovery: garim_core::Recovery::Restart,
};

// --- the counting allocator: `rust.md` allows test code a counting
// `GlobalAlloc` (approved by the maintainer on 2026-11-30) --------------

static ALLOCATIONS: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    // `const` initialisation with no destructor: reading it never allocates.
    static ARMED: Cell<bool> = const { Cell::new(false) };
}

struct Counting;

fn count_one() {
    if ARMED.with(Cell::get) {
        ALLOCATIONS.fetch_add(1, Ordering::Relaxed);
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged, so `System`'s contract is this allocator's; the counting
// touches only an atomic and a const thread-local, neither of which
// allocates or frees.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count_one();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count_one();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count_one();
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Allocations made by `work` on this thread.
fn allocations_in<T>(work: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATIONS.load(Ordering::Relaxed);
    ARMED.with(|armed| armed.set(true));
    let result = work();
    ARMED.with(|armed| armed.set(false));
    (result, ALLOCATIONS.load(Ordering::Relaxed) - before)
}

// --- counting log events -------------------------------------------------

/// Counts the WARN and INFO events logged on the calling thread. One
/// subscriber serves the whole test process, installed as the global
/// default on first use, for the reason
/// `garim-capture/src/macos/tests/log_count.rs` and
/// `garim-app/src/test_log.rs` give (a per-thread subscriber lets another
/// thread cache a callsite as never enabled; tokio-rs/tracing issues 3611
/// and 2874). A `#[cfg(test)]` helper of another crate cannot be imported,
/// so this follows the same approach. The camera helper's tests
/// (`helper`) count with it too: one test binary has one global subscriber.
pub(super) mod log_count {
    use std::cell::Cell;
    use std::sync::OnceLock;

    use tracing::field::{Field, Visit};
    use tracing::level_filters::LevelFilter;
    use tracing::{Event, Level, Metadata, Subscriber, span};

    thread_local! {
        static COUNTING: Cell<bool> = const { Cell::new(false) };
        static WARNINGS: Cell<usize> = const { Cell::new(0) };
        static INFOS: Cell<usize> = const { Cell::new(0) };
        static VERSIONED: Cell<usize> = const { Cell::new(0) };
    }

    static INSTALLED: OnceLock<bool> = OnceLock::new();

    /// The WARN and INFO events logged on a thread while it counted.
    #[derive(Clone, Copy, PartialEq, Eq, Debug)]
    pub(in crate::linux) struct Logged {
        pub(in crate::linux) warnings: usize,
        pub(in crate::linux) infos: usize,
        /// Of those, the ones that carried `version` or `version_errno`.
        pub(super) versioned: usize,
    }

    /// Runs `body` and returns its result with the WARN events logged on
    /// this thread while it ran.
    pub(super) fn count_warnings<T>(body: impl FnOnce() -> T) -> (T, usize) {
        let (result, logged) = count_logs(body);
        (result, logged.warnings)
    }

    /// Runs `body` and returns its result with the WARN and INFO events
    /// logged on this thread while it ran.
    pub(in crate::linux) fn count_logs<T>(body: impl FnOnce() -> T) -> (T, Logged) {
        let installed = *INSTALLED
            .get_or_init(|| tracing::subscriber::set_global_default(CountOnThread).is_ok());
        assert!(
            installed,
            "another global tracing subscriber was installed first"
        );
        tracing::callsite::rebuild_interest_cache();
        WARNINGS.with(|warnings| warnings.set(0));
        INFOS.with(|infos| infos.set(0));
        VERSIONED.with(|versioned| versioned.set(0));
        COUNTING.with(|counting| counting.set(true));
        let result = body();
        COUNTING.with(|counting| counting.set(false));
        let logged = Logged {
            warnings: WARNINGS.with(Cell::get),
            infos: INFOS.with(Cell::get),
            versioned: VERSIONED.with(Cell::get),
        };
        (result, logged)
    }

    /// Whether an event carries the module's version or its read's `errno`;
    /// a field that is `None` is not recorded, so it is not seen.
    struct VersionField(bool);

    impl Visit for VersionField {
        fn record_debug(&mut self, field: &Field, _: &dyn std::fmt::Debug) {
            if matches!(field.name(), "version" | "version_errno") {
                self.0 = true;
            }
        }
    }

    /// Interested in INFO and above on every thread (an answer that
    /// depended on the thread would be cached for all of them).
    struct CountOnThread;

    impl Subscriber for CountOnThread {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            *metadata.level() <= Level::INFO
        }
        fn max_level_hint(&self) -> Option<LevelFilter> {
            Some(LevelFilter::INFO)
        }
        fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }
        fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
        fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
        fn event(&self, event: &Event<'_>) {
            if !COUNTING.try_with(Cell::get).unwrap_or(false) {
                return;
            }
            let counter = match *event.metadata().level() {
                Level::WARN => &WARNINGS,
                Level::INFO => &INFOS,
                _ => return,
            };
            let _ = counter.try_with(|count| count.set(count.get() + 1));
            let mut fields = VersionField(false);
            event.record(&mut fields);
            if fields.0 {
                let _ = VERSIONED.try_with(|count| count.set(count.get() + 1));
            }
        }
        fn enter(&self, _: &span::Id) {}
        fn exit(&self, _: &span::Id) {}
    }
}

use log_count::{count_logs, count_warnings};

// --- the scripted nodes ----------------------------------------------------

/// One call on the seam; nodes are told apart by the order they were
/// opened in, from 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Call {
    Labelled,
    Open(u32),
    Capabilities(usize),
    SetFormat(usize),
    GetFormat(usize),
    CaptureFormat(usize),
    Control(usize, u32, i32),
    LoadImage(usize),
    Interval(usize, u32, u32),
    Subscribe(usize, u32),
    NextEvent(usize),
    MapBuffers(usize),
    /// The node, the buffer, the length and a checksum of the bytes
    /// filled.
    Fill(usize, u32, usize, u64),
    /// The node and the buffer.
    Queue(usize, u32),
    StartStream(usize),
    Close(usize),
}

/// What the test reads back. Every buffer is reserved before a test arms
/// the allocation count, so recording allocates nothing.
struct Shared {
    log: RefCell<Vec<Call>>,
    /// The bytes the last `load_image` got.
    image: RefCell<Vec<u8>>,
    /// The bytes the last `fill` that succeeded got.
    written: RefCell<Vec<u8>>,
    /// Nodes opened and not yet dropped.
    open: Cell<usize>,
    /// The module's version reads, counted apart from `log` so the calls of
    /// a take stay in the order the take makes them.
    version_reads: Cell<usize>,
    /// The probes of the helper's holding lock, counted apart from `log`
    /// for the same reason.
    probes: Cell<usize>,
}

impl Shared {
    fn record(&self, call: Call) {
        self.log.borrow_mut().push(call);
    }

    fn log(&self) -> Vec<Call> {
        self.log.borrow().clone()
    }

    fn clear(&self) {
        self.log.borrow_mut().clear();
    }

    /// The calls that write to the device's frame buffers or start its
    /// stream: fills, queues and stream starts.
    fn writes(&self) -> usize {
        self.count(|call| {
            matches!(
                call,
                Call::Fill(..) | Call::Queue(..) | Call::StartStream(_)
            )
        })
    }

    /// The buffers queued, in order.
    fn queued(&self) -> Vec<u32> {
        let log = self.log.borrow();
        let queued = log.iter().filter_map(|call| match call {
            Call::Queue(_, index) => Some(*index),
            _ => None,
        });
        queued.collect()
    }

    /// The log without the usage-event reads, which every send makes.
    fn frame_calls(&self) -> Vec<Call> {
        let log = self.log.borrow();
        let calls = log
            .iter()
            .filter(|call| !matches!(call, Call::NextEvent(_)));
        calls.copied().collect()
    }

    fn count(&self, wanted: fn(&Call) -> bool) -> usize {
        self.log.borrow().iter().filter(|call| wanted(call)).count()
    }
}

/// A checksum of `bytes` that allocates nothing: FNV-1a over their 8-byte
/// words. (A rotate-and-xor fold cancels to zero on a frame of one
/// repeated word, as the placeholder is, and could not tell it from zeros.)
fn checksum(bytes: &[u8]) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let (words, rest) = bytes.as_chunks::<8>();
    let sum = words.iter().fold(0xcbf2_9ce4_8422_2325_u64, |sum, word| {
        (sum ^ u64::from_le_bytes(*word)).wrapping_mul(PRIME)
    });
    rest.iter().fold(sum, |sum, byte| {
        (sum ^ u64::from(*byte)).wrapping_mul(PRIME)
    })
}

/// A control that arms the device: every one but `keep_format`, which the
/// take clears once the format is asked for and the role proven, before
/// the others.
fn arming(call: &Call) -> bool {
    matches!(call, Call::Control(_, id, _) if *id != CID_KEEP_FORMAT)
}

fn granted() -> PixFormat {
    ASKED
}

fn capabilities(driver: &str, card: &str, capture: bool, output: bool) -> Capabilities {
    let mut caps = Capabilities {
        driver: [0; 16],
        card: [0; 32],
        capture,
        output,
    };
    caps.driver[..driver.len()].copy_from_slice(driver.as_bytes());
    caps.card[..card.len()].copy_from_slice(card.as_bytes());
    caps
}

/// A node's answers, in call order per call; an empty queue answers as a
/// fresh exclusive device with no other opener would.
#[derive(Default)]
struct Answers {
    capabilities: Option<Result<Capabilities, Errno>>,
    set_format: VecDeque<Result<PixFormat, Errno>>,
    get_format: VecDeque<Result<PixFormat, Errno>>,
    capture_format: VecDeque<Result<(), Errno>>,
    /// A control id that fails, and how.
    control: Option<(u32, Errno)>,
    load_image: Option<Errno>,
    interval: Option<Errno>,
    subscribe: Vec<(u32, Errno)>,
    events: VecDeque<Result<Option<Event>, Errno>>,
    /// `map_buffers`'s answer; `None` grants the module's default count.
    grant: Option<Result<NonZeroU32, Errno>>,
    fills: VecDeque<Result<(), Errno>>,
    queues: VecDeque<Result<(), Errno>>,
    start_stream: Option<Errno>,
}

/// The module's default buffer count, `v4l2loopback-ctl add` without `-b`.
const DEFAULT_GRANT: u32 = 2;

impl Answers {
    fn set_format(mut self, answer: Result<PixFormat, Errno>) -> Answers {
        self.set_format.push_back(answer);
        self
    }

    fn get_format(mut self, answer: Result<PixFormat, Errno>) -> Answers {
        self.get_format.push_back(answer);
        self
    }

    /// `ENUM_FMT(CAPTURE)` succeeds: a descriptor in the image role.
    fn image_role(mut self) -> Answers {
        self.capture_format.push_back(Ok(()));
        self
    }

    fn capabilities(mut self, caps: Capabilities) -> Answers {
        self.capabilities = Some(Ok(caps));
        self
    }

    fn refuse_subscribe(mut self, event: u32, errno: i32) -> Answers {
        self.subscribe.push((event, Errno(errno)));
        self
    }

    /// `map_buffers` grants `count` buffers (from 1).
    fn grant(mut self, count: u32) -> Answers {
        self.grant = Some(Ok(NonZeroU32::new(count).unwrap()));
        self
    }
}

struct ScriptedNode {
    id: usize,
    answers: RefCell<Answers>,
    shared: Rc<Shared>,
    /// The buffers `map_buffers` granted; `fill` and `queue` refuse an
    /// index at or above it with `EINVAL`, as the real node and the module
    /// do.
    granted: Cell<u32>,
}

impl Drop for ScriptedNode {
    fn drop(&mut self) {
        self.shared.record(Call::Close(self.id));
        self.shared.open.set(self.shared.open.get() - 1);
    }
}

impl Node for ScriptedNode {
    fn capabilities(&self) -> Result<Capabilities, Errno> {
        self.shared.record(Call::Capabilities(self.id));
        self.answers
            .borrow()
            .capabilities
            .unwrap_or_else(|| Ok(capabilities("v4l2 loopback", LABEL, false, true)))
    }

    fn set_output_format(&self, asked: &PixFormat) -> Result<PixFormat, Errno> {
        assert_eq!(*asked, ASKED);
        self.shared.record(Call::SetFormat(self.id));
        self.answers
            .borrow_mut()
            .set_format
            .pop_front()
            .unwrap_or(Ok(granted()))
    }

    fn output_format(&self) -> Result<PixFormat, Errno> {
        self.shared.record(Call::GetFormat(self.id));
        self.answers
            .borrow_mut()
            .get_format
            .pop_front()
            .unwrap_or(Ok(granted()))
    }

    fn first_capture_format(&self) -> Result<(), Errno> {
        self.shared.record(Call::CaptureFormat(self.id));
        let answer = self.answers.borrow_mut().capture_format.pop_front();
        answer.unwrap_or(Err(Errno(libc::EINVAL)))
    }

    fn set_control(&self, id: u32, value: i32) -> Result<(), Errno> {
        self.shared.record(Call::Control(self.id, id, value));
        match self.answers.borrow().control {
            Some((failing, errno)) if failing == id => Err(errno),
            _ => Ok(()),
        }
    }

    fn load_image(&self, picture: &[u8]) -> Result<(), Errno> {
        self.shared.record(Call::LoadImage(self.id));
        if let Some(errno) = self.answers.borrow().load_image {
            return Err(errno);
        }
        let mut image = self.shared.image.borrow_mut();
        image.clear();
        image.extend_from_slice(picture);
        Ok(())
    }

    fn set_interval(&self, numerator: u32, denominator: u32) -> Result<(), Errno> {
        self.shared
            .record(Call::Interval(self.id, numerator, denominator));
        self.answers.borrow().interval.map_or(Ok(()), Err)
    }

    fn subscribe(&self, event: u32) -> Result<(), Errno> {
        self.shared.record(Call::Subscribe(self.id, event));
        let answers = self.answers.borrow();
        let refused = answers.subscribe.iter().find(|(id, _)| *id == event);
        refused.map_or(Ok(()), |&(_, errno)| Err(errno))
    }

    fn next_event(&self) -> Result<Option<Event>, Errno> {
        self.shared.record(Call::NextEvent(self.id));
        self.answers
            .borrow_mut()
            .events
            .pop_front()
            .unwrap_or(Ok(None))
    }

    fn map_buffers(&mut self) -> Result<NonZeroU32, Errno> {
        self.shared.record(Call::MapBuffers(self.id));
        let default = NonZeroU32::new(DEFAULT_GRANT).unwrap();
        let answer = self.answers.borrow().grant.unwrap_or(Ok(default));
        if let Ok(count) = answer {
            self.granted.set(count.get());
        }
        answer
    }

    fn fill(&self, index: u32, picture: &[u8]) -> Result<(), Errno> {
        let call = Call::Fill(self.id, index, picture.len(), checksum(picture));
        self.shared.record(call);
        if index >= self.granted.get() {
            return Err(Errno(libc::EINVAL));
        }
        let answer = self.answers.borrow_mut().fills.pop_front();
        let answer = answer.unwrap_or(Ok(()));
        if answer.is_ok() {
            let mut written = self.shared.written.borrow_mut();
            written.clear();
            written.extend_from_slice(picture);
        }
        answer
    }

    fn queue(&self, index: u32) -> Result<(), Errno> {
        self.shared.record(Call::Queue(self.id, index));
        if index >= self.granted.get() {
            return Err(Errno(libc::EINVAL));
        }
        let answer = self.answers.borrow_mut().queues.pop_front();
        answer.unwrap_or(Ok(()))
    }

    fn start_stream(&self) -> Result<(), Errno> {
        self.shared.record(Call::StartStream(self.id));
        self.answers.borrow().start_stream.map_or(Ok(()), Err)
    }
}

/// The sysfs names by node number, and the answers of each open in turn;
/// opens past the scripted ones get a fresh exclusive device.
struct Scripted {
    names: Vec<(u32, &'static [u8])>,
    opens: VecDeque<Result<Answers, Errno>>,
    /// The module's version for each take in turn; past them, 0.15.3.
    versions: VecDeque<Result<ModuleVersion, Errno>>,
    /// What the probe of the helper's holding lock answers, until changed;
    /// `None` makes a probe panic, so a test that scripts no answer proves
    /// no probe was made.
    holding: Option<bool>,
    /// Answers given first, one per probe, each becoming `holding`.
    holding_next: VecDeque<bool>,
    next_id: usize,
    shared: Rc<Shared>,
}

impl Scripted {
    /// The probe of the helper's holding lock answers `holds`.
    fn helper_holds(mut self, holds: bool) -> Scripted {
        self.holding = Some(holds);
        self
    }

    fn open_then(mut self, answer: Result<Answers, Errno>) -> Scripted {
        self.opens.push_back(answer);
        self
    }

    fn version_then(mut self, answer: Result<ModuleVersion, Errno>) -> Scripted {
        self.versions.push_back(answer);
        self
    }
}

/// A version attribute holding `text`, read into a zeroed buffer.
fn version(text: &str) -> ModuleVersion {
    version_in([0; 64], text.as_bytes())
}

/// `text` read into `buffer`, which keeps what it held past it.
fn version_in(mut buffer: [u8; 64], text: &[u8]) -> ModuleVersion {
    buffer[..text.len()].copy_from_slice(text);
    ModuleVersion::new(buffer, text.len())
}

impl Nodes for Scripted {
    type Node = ScriptedNode;

    fn labelled(&mut self, label: &str, found: &mut NodeNumbers) -> Result<(), Errno> {
        self.shared.record(Call::Labelled);
        for &(number, name) in &self.names {
            if name_matches(name, label) {
                found.push(number);
            }
        }
        Ok(())
    }

    fn open(&mut self, number: u32) -> Result<ScriptedNode, Errno> {
        self.shared.record(Call::Open(number));
        let answers = self
            .opens
            .pop_front()
            .unwrap_or_else(|| Ok(Answers::default()))?;
        let id = self.next_id;
        self.next_id += 1;
        self.shared.open.set(self.shared.open.get() + 1);
        Ok(ScriptedNode {
            id,
            answers: RefCell::new(answers),
            shared: Rc::clone(&self.shared),
            granted: Cell::new(0),
        })
    }

    fn module_version(&mut self) -> Result<ModuleVersion, Errno> {
        self.shared
            .version_reads
            .set(self.shared.version_reads.get() + 1);
        let answer = self.versions.pop_front();
        answer.unwrap_or_else(|| Ok(version("0.15.3\n")))
    }

    fn helper_holds(&mut self) -> bool {
        self.shared.probes.set(self.shared.probes.get() + 1);
        if let Some(next) = self.holding_next.pop_front() {
            self.holding = Some(next);
        }
        self.holding
            .expect("a probe of the helper's lock that the test did not script")
    }
}

/// One device labelled Garim Camera at `/dev/video10`.
fn device() -> Scripted {
    Scripted {
        names: vec![(10, b"Garim Camera\n")],
        opens: VecDeque::new(),
        versions: VecDeque::new(),
        holding: None,
        holding_next: VecDeque::new(),
        next_id: 0,
        shared: Rc::new(Shared {
            log: RefCell::new(Vec::with_capacity(4096)),
            image: RefCell::new(Vec::with_capacity(YUYV_LEN)),
            written: RefCell::new(Vec::with_capacity(YUYV_LEN)),
            open: Cell::new(0),
            version_reads: Cell::new(0),
            probes: Cell::new(0),
        }),
    }
}

fn camera(script: Scripted) -> (Camera<Scripted>, Rc<Shared>) {
    let shared = Rc::clone(&script.shared);
    (Camera::new(script).unwrap(), shared)
}

/// A camera that took the device; the session is still `NotFeeding` (the
/// first whole frame written sets `Owner`), and the log is cleared.
fn started(script: Scripted) -> (Camera<Scripted>, Rc<Shared>) {
    let (mut camera, shared) = camera(script);
    camera.start().unwrap();
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    shared.clear();
    (camera, shared)
}

/// The answers of a node another writer holds: `S_FMT` refused as busy.
fn held() -> Result<Answers, Errno> {
    Ok(Answers::default().set_format(Err(Errno(libc::EBUSY))))
}

/// The node's answers while it feeds: the first open's.
fn feeding_with(answers: Answers) -> (Camera<Scripted>, Rc<Shared>) {
    started(device().open_then(Ok(answers)))
}

/// The answers of the node that feeds, set after the take.
fn with_answers(camera: &Camera<Scripted>, change: impl FnOnce(&mut Answers)) {
    match &camera.state {
        State::Feeding { node, .. } => change(&mut node.answers.borrow_mut()),
        _ => panic!("not feeding"),
    }
}

fn neutral<'a>(loan: OutputLoan<'a>) -> Option<Published<'a>> {
    let id = loan.id();
    OutputFrame::neutral(loan).publish(id).ok()
}

fn send_neutral(camera: &mut Camera<Scripted>) -> Result<SendOutcome, StageError> {
    camera.send_with(neutral)
}

/// Fills every pixel of the output with one BGRA value.
struct Fill([u8; 4]);

impl Cover for Fill {
    fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        for pixel in out.plane_mut().0.as_chunks_mut::<4>().0 {
            *pixel = self.0;
        }
        Ok(())
    }
}

/// A camera picture and a plan made before a send, so the send is all an
/// allocation count sees.
pub(super) struct Picture {
    input: FrameBuffer,
    plan: CoverPlan,
    cover: Fill,
}

fn zero() -> CaptureTime {
    CaptureTime::from_duration(Duration::ZERO)
}

pub(super) fn picture(pixel: [u8; 4]) -> Picture {
    let size = FrameSize::new(WIDTH as u32, HEIGHT as u32).unwrap();
    let input = FrameBuffer::new(PixelFormat::Bgra8, size).unwrap();
    let stamp = input.frame(fixed_generation(1), 0, zero()).stamp();
    Picture {
        plan: fake_plan(stamp, PolicyOutput::NoPerson, &[]),
        input,
        cover: Fill(pixel),
    }
}

pub(super) fn send_picture<N: Nodes>(
    camera: &mut Camera<N>,
    picture: &mut Picture,
) -> Result<SendOutcome, StageError> {
    let config = PolicyConfig::default();
    camera.send_with(|loan| {
        let id = loan.id();
        let input = picture.input.frame(fixed_generation(1), 0, zero());
        compose(input, &picture.plan, &config, &mut picture.cover, loan)
            .publish(id)
            .ok()
    })
}

/// The YUYV of a whole frame of `pixel`, by the conversion under test.
pub(super) fn converted(pixel: [u8; 4]) -> Vec<u8> {
    let mut yuyv = vec![0; YUYV_LEN];
    assert!(yuyv::convert(&pixel.repeat(WIDTH * HEIGHT), &mut yuyv));
    yuyv
}

/// After a take that did not end as the owner: nothing written, every
/// node closed.
fn assert_nothing_written_and_closed(shared: &Shared) {
    assert_eq!(shared.writes(), 0, "{:?}", shared.log());
    assert_eq!(
        shared.open.get(),
        0,
        "a node is left open: {:?}",
        shared.log()
    );
}

/// A refused start: its error and session, readers `Known(0)` with an
/// absent driver and `Unknown` otherwise, nothing written, every node
/// closed, and a send after it feeds nothing.
fn assert_refused(script: Scripted, error: StageError, session: SessionState) -> Rc<Shared> {
    let (mut camera, shared) = camera(script);
    assert_eq!(camera.start(), Err(error));
    assert_eq!(camera.signals().session(), session);
    let readers = if session == SessionState::DriverAbsent {
        ReaderCount::Known(0)
    } else {
        ReaderCount::Unknown
    };
    assert_eq!(camera.signals().readers(), readers);
    assert_nothing_written_and_closed(&shared);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::NotFeeding));
    assert_eq!(shared.writes(), 0);
    shared
}

/// A start that finds the device held: `WaitForDevice`, session
/// `NotFeeding` (not absent, not `NotOwner`), readers `Unknown`, nothing
/// written, every node closed.
fn assert_held(script: Scripted) -> Rc<Shared> {
    let (mut camera, shared) = camera(script.helper_holds(false));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    assert_nothing_written_and_closed(&shared);
    shared
}

// --- finding the node --------------------------------------------------------

#[test]
fn a_name_with_its_newline_matches_and_a_longer_name_does_not() {
    assert!(name_matches(b"Garim Camera\n", LABEL));
    assert!(name_matches(b"Garim Camera", LABEL));
    assert!(!name_matches(b"Garim Camera\n\n", LABEL));
    assert!(!name_matches(b"Garim Camera 2\n", LABEL));
    assert!(!name_matches(b"Garim Camer\n", LABEL));
    assert!(!name_matches(b"garim camera\n", LABEL));
    assert!(!name_matches(b"", LABEL));
}

#[test]
fn only_video_entries_are_looked_at() {
    assert_eq!(video_number("video0"), Some(0));
    assert_eq!(video_number("video10"), Some(10));
    for other in [
        "vbi0",
        "radio0",
        "v4l-subdev0",
        "swradio0",
        "v4l-touch0",
        "video",
        "video1a",
        "video-1",
        "xvideo1",
    ] {
        assert_eq!(video_number(other), None, "{other}");
    }
}

#[test]
fn a_kernel_text_field_matches_whole_not_by_prefix() {
    assert!(field_is(b"v4l2 loopback\0\0\0", "v4l2 loopback"));
    assert!(!field_is(b"v4l2 loopbackx\0\0", "v4l2 loopback"));
    assert!(!field_is(b"v4l2 loopbac\0\0\0\0", "v4l2 loopback"));
    assert!(field_is(b"0123456789abcdef", "0123456789abcdef"));
}

#[test]
fn no_node_with_the_label_is_driver_absent() {
    let mut script = device();
    script.names = vec![(0, b"Integrated Camera\n"), (10, b"Garim Camera 2\n")];
    let shared = assert_refused(script, WAIT_FOR_DEVICE, SessionState::DriverAbsent);
    assert_eq!(shared.count(|call| matches!(call, Call::Open(_))), 0);
}

#[test]
fn an_absent_driver_reads_driver_absent_with_no_readers() {
    let mut script = device();
    script.names.clear();
    let (mut camera, _shared) = camera(script);
    for _ in 0..2 {
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
        assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
        assert_eq!(camera.signals().readers(), ReaderCount::Known(0));
    }
}

#[test]
fn two_devices_with_the_label_are_an_error() {
    let mut script = device();
    script.names = vec![(10, b"Garim Camera\n"), (11, b"Garim Camera\n")];
    let shared = assert_refused(script, RESTART, SessionState::NotFeeding);
    assert_eq!(shared.count(|call| matches!(call, Call::Open(_))), 0);
}

#[test]
fn a_wrong_driver_or_card_is_driver_absent() {
    for caps in [
        capabilities("uvcvideo", LABEL, true, false),
        capabilities("v4l2 loopback", "Garim Camera 2", false, true),
        capabilities("v4l2 loopback", "Garim Camer", false, true),
    ] {
        let script = device().open_then(Ok(Answers::default().capabilities(caps)));
        let shared = assert_refused(script, WAIT_FOR_DEVICE, SessionState::DriverAbsent);
        assert_eq!(shared.count(|call| matches!(call, Call::SetFormat(_))), 0);
    }
}

// --- the take ------------------------------------------------------------------

#[test]
fn the_take_calls_in_order() {
    let (mut camera, shared) = camera(device());
    assert_eq!(camera.start(), Ok(()));
    let placeholder = checksum(&shared.image.borrow());
    let log = shared.log();
    let (setup, priming) = log.split_at(16);
    assert_eq!(
        setup,
        [
            Call::Labelled,
            Call::Open(10),
            Call::Capabilities(0),
            Call::SetFormat(0),
            Call::CaptureFormat(0),
            Call::Control(0, CID_KEEP_FORMAT, 0),
            Call::Control(0, CID_SUSTAIN_FRAMERATE, 0),
            Call::Control(0, CID_TIMEOUT, 333),
            Call::Control(0, CID_TIMEOUT_IMAGE_IO, 1),
            Call::Open(10),
            Call::SetFormat(1),
            Call::LoadImage(1),
            Call::Close(1),
            Call::Interval(0, 1, 30),
            Call::Subscribe(0, USAGE_UPSTREAM),
            Call::Subscribe(0, USAGE_UBUNTU),
        ]
    );
    assert_eq!(
        priming,
        [
            Call::MapBuffers(0),
            Call::Fill(0, 0, YUYV_LEN, placeholder),
            Call::Fill(0, 1, YUYV_LEN, placeholder),
            Call::Queue(0, 0),
            Call::StartStream(0),
            Call::Queue(0, 1),
        ]
    );
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    assert_eq!(shared.open.get(), 1);
}

/// The priming calls of a take on a device that grants `grant` buffers:
/// the log from `MapBuffers` on, and the placeholder's checksum.
fn priming_with(grant: u32) -> (Vec<Call>, u64) {
    let script = device().open_then(Ok(Answers::default().grant(grant)));
    let (mut camera, shared) = camera(script);
    assert_eq!(camera.start(), Ok(()));
    let log = shared.log();
    let map = log.iter().position(|call| *call == Call::MapBuffers(0));
    (
        log[map.unwrap()..].to_vec(),
        checksum(&shared.image.borrow()),
    )
}

#[test]
fn the_take_fills_every_buffer_then_queues_all_but_the_last_starts_and_queues_the_last() {
    let (priming, placeholder) = priming_with(4);
    assert_ne!(
        placeholder,
        checksum(&vec![0; YUYV_LEN]),
        "the checksum tells them apart"
    );
    let fill = |index| Call::Fill(0, index, YUYV_LEN, placeholder);
    assert_eq!(
        priming,
        [
            Call::MapBuffers(0),
            fill(0),
            fill(1),
            fill(2),
            fill(3),
            Call::Queue(0, 0),
            Call::Queue(0, 1),
            Call::Queue(0, 2),
            Call::StartStream(0),
            Call::Queue(0, 3),
        ]
    );
}

#[test]
fn a_take_with_one_buffer_fills_starts_and_queues() {
    let (priming, placeholder) = priming_with(1);
    assert_eq!(
        priming,
        [
            Call::MapBuffers(0),
            Call::Fill(0, 0, YUYV_LEN, placeholder),
            Call::StartStream(0),
            Call::Queue(0, 0),
        ]
    );
}

#[test]
fn a_take_with_the_modules_default_of_two_buffers() {
    let (priming, placeholder) = priming_with(DEFAULT_GRANT);
    assert_eq!(
        priming,
        [
            Call::MapBuffers(0),
            Call::Fill(0, 0, YUYV_LEN, placeholder),
            Call::Fill(0, 1, YUYV_LEN, placeholder),
            Call::Queue(0, 0),
            Call::StartStream(0),
            Call::Queue(0, 1),
        ]
    );
}

/// The buffers are busy (mapped by another program, or another opener
/// holds the stream): `REQBUFS` is refused with `EBUSY`, the take is held,
/// and the state is logged once when it begins.
#[test]
fn busy_buffers_leave_the_device_held() {
    let busy = || {
        Ok(Answers {
            grant: Some(Err(Errno(libc::EBUSY))),
            ..Answers::default()
        })
    };
    // Each take opens the writer, then the image's descriptor.
    let image = || Ok(Answers::default());
    let script = device()
        .open_then(busy())
        .open_then(image())
        .open_then(busy())
        .open_then(image())
        .helper_holds(false);
    let (mut camera, shared) = camera(script);
    let ((), logged) = count_logs(|| {
        for _ in 0..2 {
            assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
            assert_eq!(camera.signals().session(), SessionState::NotFeeding);
            assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
            assert_nothing_written_and_closed(&shared);
        }
    });
    assert_eq!(logged.infos, 1, "one line when the held state begins");
    assert_eq!(logged.warnings, 0);
    assert_eq!(shared.count(|call| matches!(call, Call::MapBuffers(_))), 2);
}

/// `map_buffers` refuses a grant of 0 with `EINVAL` (the type it returns
/// cannot hold 0): the take is refused, nothing filled.
#[test]
fn a_grant_of_zero_refuses_the_take() {
    let answers = Answers {
        grant: Some(Err(Errno(libc::EINVAL))),
        ..Answers::default()
    };
    let shared = assert_refused(
        device().open_then(Ok(answers)),
        RESTART,
        SessionState::NotFeeding,
    );
    assert_eq!(shared.count(|call| matches!(call, Call::MapBuffers(_))), 1);
}

/// One way a priming call fails, on a device that grants 3 buffers.
fn priming_failure(at: &str, errno: Errno) -> Answers {
    let mut answers = Answers::default().grant(3);
    match at {
        "map" => answers.grant = Some(Err(errno)),
        "fill 0" => answers.fills = VecDeque::from([Err(errno)]),
        "fill 2" => answers.fills = VecDeque::from([Ok(()), Ok(()), Err(errno)]),
        "queue 0" => answers.queues = VecDeque::from([Err(errno)]),
        "queue 1" => answers.queues = VecDeque::from([Ok(()), Err(errno)]),
        "start" => answers.start_stream = Some(errno),
        "queue 2" => answers.queues = VecDeque::from([Ok(()), Ok(()), Err(errno)]),
        _ => panic!("{at}"),
    }
    answers
}

#[test]
fn a_failure_at_each_priming_call_refuses_the_take_and_closes() {
    let cases = [
        (libc::EIO, RESTART, SessionState::NotFeeding),
        (libc::EINVAL, RESTART, SessionState::NotFeeding),
        (libc::ENODEV, WAIT_FOR_DEVICE, SessionState::DriverAbsent),
        (libc::ENXIO, WAIT_FOR_DEVICE, SessionState::DriverAbsent),
    ];
    let steps = [
        "map", "fill 0", "fill 2", "queue 0", "queue 1", "start", "queue 2",
    ];
    for (errno, error, session) in cases {
        for at in steps {
            let answers = priming_failure(at, Errno(errno));
            let (mut camera, shared) = camera(device().open_then(Ok(answers)));
            assert_eq!(camera.start(), Err(error), "{errno} at {at}");
            assert_eq!(camera.signals().session(), session, "{errno} at {at}");
            assert_eq!(shared.open.get(), 0, "the node is dropped");
            let log = shared.log();
            assert_eq!(log.last(), Some(&Call::Close(0)), "{at}: {log:?}");
            let failing = &log[log.len() - 2];
            let expected = match at {
                "map" => matches!(failing, Call::MapBuffers(0)),
                "fill 0" => matches!(failing, Call::Fill(0, 0, ..)),
                "fill 2" => matches!(failing, Call::Fill(0, 2, ..)),
                "queue 0" => *failing == Call::Queue(0, 0),
                "queue 1" => *failing == Call::Queue(0, 1),
                "start" => *failing == Call::StartStream(0),
                _ => *failing == Call::Queue(0, 2),
            };
            assert!(expected, "nothing after the failing call at {at}: {log:?}");
            assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::NotFeeding));
        }
    }
}

#[test]
fn a_refused_take_primes_nothing() {
    let caps = capabilities("v4l2 loopback", LABEL, true, true);
    let refusals = [
        device().open_then(Ok(Answers::default().capabilities(caps))),
        device().open_then(held()),
        device().open_then(Err(Errno(libc::EBUSY))),
        device().open_then(Ok(Answers {
            interval: Some(Errno(libc::EIO)),
            ..Answers::default()
        })),
        device().open_then(Ok(Answers::default()
            .refuse_subscribe(USAGE_UPSTREAM, libc::EINVAL)
            .refuse_subscribe(USAGE_UBUNTU, libc::EINVAL))),
    ];
    for script in refusals {
        let (mut camera, shared) = camera(script.helper_holds(false));
        assert!(camera.start().is_err());
        assert_eq!(shared.writes(), 0, "{:?}", shared.log());
    }
}

#[test]
fn the_placeholder_is_the_neutral_frame() {
    let (_camera, shared) = started(device());
    let image = shared.image.borrow();
    assert_eq!(image.len(), YUYV_LEN);
    // The neutral colour [0x80, 0x80, 0x80]: Y 126, U 128, V 128.
    assert!(
        image
            .as_chunks::<4>()
            .0
            .iter()
            .all(|pair| *pair == [126, 128, 126, 128])
    );
}

#[test]
fn start_twice_keeps_feeding() {
    let (mut camera, shared) = started(device());
    camera.signals().take_written();
    assert_eq!(camera.start(), Ok(()));
    assert!(shared.log().is_empty(), "{:?}", shared.log());
    assert_eq!(camera.signals().take_written(), [], "nothing written");
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
}

/// The asked size and fourcc with another stride or image size: a layout
/// the module computed differently, which no retry on this descriptor
/// changes.
#[test]
fn a_layout_other_than_asked_is_format_not_granted() {
    type Change = fn(&mut PixFormat);
    let changes: [(&str, Change); 2] = [
        ("stride", |pix| pix.bytes_per_line = 2624),
        ("image size", |pix| pix.size_image += 1),
    ];
    for (what, change) in changes {
        let mut other = ASKED;
        change(&mut other);
        let answers = Answers::default().set_format(Ok(other));
        let shared = assert_refused(
            device().open_then(Ok(answers)),
            RESTART,
            SessionState::NotFeeding,
        );
        assert_eq!(
            shared.count(|call| matches!(call, Call::SetFormat(_))),
            1,
            "{what}"
        );
        assert_eq!(shared.count(arming), 0, "{what}");
    }
}

/// Another opener (a reader that stayed after its writer left) holds the
/// device's format at another size: the module grants that format to every
/// `S_FMT`, before and after `keep_format` is cleared (measured in the
/// Linux test guest on 0.15.3). That is a held device, not an error.
#[test]
fn a_reader_holding_another_format_is_held_not_restart() {
    type Change = fn(&mut PixFormat);
    let changes: [(&str, Change); 3] = [
        ("width", |pix| pix.width = 640),
        ("height", |pix| pix.height = 480),
        ("fourcc", |pix| pix.fourcc = u32::from_le_bytes(*b"YU12")),
    ];
    for (what, change) in changes {
        let mut held = ASKED;
        change(&mut held);
        let answers = Answers::default().set_format(Ok(held)).set_format(Ok(held));
        let shared = assert_held(device().open_then(Ok(answers)));
        let log = shared.log();
        assert_eq!(
            log[3..7],
            [
                Call::SetFormat(0),
                Call::CaptureFormat(0),
                Call::Control(0, CID_KEEP_FORMAT, 0),
                Call::SetFormat(0),
            ],
            "{what}: {log:?}"
        );
        assert_eq!(shared.count(arming), 0, "{what}");
    }
}

#[test]
fn a_device_locked_at_another_size_is_cleared_and_taken() {
    let mut locked = ASKED;
    locked.width = 640;
    let answers = Answers::default().set_format(Ok(locked));
    let (mut camera, shared) = camera(device().open_then(Ok(answers)));
    assert_eq!(camera.start(), Ok(()));
    let log = shared.log();
    assert_eq!(
        log[2..7],
        [
            Call::Capabilities(0),
            Call::SetFormat(0),
            Call::CaptureFormat(0),
            Call::Control(0, CID_KEEP_FORMAT, 0),
            Call::SetFormat(0),
        ],
        "{log:?}"
    );
}

/// A device at another size whose second `S_FMT` is refused as busy: a
/// mapping that outlived its descriptor holds the buffers. Held, with
/// `keep_format` the one control written.
#[test]
fn a_locked_device_with_a_reader_is_not_taken() {
    let mut locked = ASKED;
    locked.width = 640;
    let answers = Answers::default()
        .set_format(Ok(locked))
        .set_format(Err(Errno(libc::EBUSY)));
    let shared = assert_held(device().open_then(Ok(answers)));
    let controls: Vec<Call> = shared
        .log()
        .into_iter()
        .filter(|call| matches!(call, Call::Control(..)))
        .collect();
    assert_eq!(controls, [Call::Control(0, CID_KEEP_FORMAT, 0)]);
}

// --- a held device ---------------------------------------------------------------

#[test]
fn a_held_device_is_wait_for_device_on_every_start() {
    let script = device()
        .open_then(held())
        .open_then(held())
        .open_then(held())
        .helper_holds(false);
    let (mut camera, shared) = camera(script);
    let ((), logged) = count_logs(|| {
        for _ in 0..3 {
            assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
            assert_eq!(camera.signals().session(), SessionState::NotFeeding);
            assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
            assert_nothing_written_and_closed(&shared);
        }
    });
    assert_eq!(logged.infos, 1, "one line when the held state begins");
    assert_eq!(logged.warnings, 0);
}

#[test]
fn a_held_device_is_taken_by_a_later_start() {
    let (mut camera, shared) = camera(device().open_then(held()).helper_holds(false));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.signals().session(), SessionState::Owner);
    assert_eq!(shared.queued(), [0, 1, 0], "primed, then the first frame");
}

#[test]
fn a_held_try_changes_nothing_on_the_device() {
    let held_answers: [Result<Answers, Errno>; 4] = [
        held(),
        Err(Errno(libc::EBUSY)),
        Ok(Answers::default()
            .set_format(Err(Errno(libc::EINVAL)))
            .get_format(Err(Errno(libc::EINVAL)))),
        Ok(Answers::default()
            .set_format(Err(Errno(libc::EINVAL)))
            .set_format(Err(Errno(libc::EBUSY)))),
    ];
    for answers in held_answers {
        let shared = assert_held(device().open_then(answers));
        let log = shared.log();
        assert!(
            log.iter().all(|call| !matches!(call, Call::Control(..))),
            "{log:?}"
        );
    }
}

#[test]
fn a_holder_in_another_format_is_held() {
    let mut other = ASKED;
    other.width = 640;
    let answers = Answers::default()
        .set_format(Err(Errno(libc::EBUSY)))
        .get_format(Ok(other));
    assert_held(device().open_then(Ok(answers)));
}

#[test]
fn an_s_fmt_einval_with_a_streaming_writer_is_held() {
    let answers = Answers::default()
        .set_format(Err(Errno(libc::EINVAL)))
        .get_format(Err(Errno(libc::EINVAL)));
    let shared = assert_held(device().open_then(Ok(answers)));
    assert_eq!(shared.count(|call| matches!(call, Call::SetFormat(_))), 1);
}

#[test]
fn an_s_fmt_einval_twice_without_a_writer_is_an_error() {
    let answers = Answers::default()
        .set_format(Err(Errno(libc::EINVAL)))
        .set_format(Err(Errno(libc::EINVAL)));
    assert_refused(
        device().open_then(Ok(answers)),
        RESTART,
        SessionState::NotFeeding,
    );
}

#[test]
fn an_s_fmt_einval_whose_writer_left_before_g_fmt_is_retried() {
    let answers = Answers::default().set_format(Err(Errno(libc::EINVAL)));
    let (mut camera, shared) = camera(device().open_then(Ok(answers)));
    assert_eq!(camera.start(), Ok(()));
    let on_first: Vec<Call> = shared
        .log()
        .into_iter()
        .filter(|call| matches!(call, Call::SetFormat(0) | Call::GetFormat(0)))
        .collect();
    assert_eq!(
        on_first,
        [Call::SetFormat(0), Call::GetFormat(0), Call::SetFormat(0)]
    );
}

#[test]
fn an_s_fmt_einval_then_ebusy_is_held() {
    let answers = Answers::default()
        .set_format(Err(Errno(libc::EINVAL)))
        .set_format(Err(Errno(libc::EBUSY)));
    let shared = assert_held(device().open_then(Ok(answers)));
    assert_eq!(shared.count(|call| matches!(call, Call::SetFormat(0))), 2);
}

#[test]
fn an_open_refused_as_busy_is_held() {
    let shared = assert_held(device().open_then(Err(Errno(libc::EBUSY))));
    assert_eq!(shared.count(|call| matches!(call, Call::Open(_))), 1);
}

/// `EACCES` is not an `errno` the take reads: `take::failed` maps every
/// `errno` it does not name to `Restart`, never to a held device.
#[test]
fn an_open_refused_for_permission_is_restart_not_held() {
    for errno in [libc::EACCES, libc::EPERM] {
        let shared = assert_refused(
            device().open_then(Err(Errno(errno))),
            RESTART,
            SessionState::NotFeeding,
        );
        assert_eq!(shared.count(|call| matches!(call, Call::Open(_))), 1);
    }
}

#[test]
fn a_failed_image_load_on_a_device_that_went_is_driver_absent() {
    let image = Answers {
        load_image: Some(Errno(libc::ENODEV)),
        ..Answers::default()
    };
    let script = device()
        .open_then(Ok(Answers::default()))
        .open_then(Ok(image));
    assert_refused(script, WAIT_FOR_DEVICE, SessionState::DriverAbsent);
}

#[test]
fn a_subscribe_on_a_device_that_went_is_driver_absent() {
    for errno in [libc::ENODEV, libc::ENXIO] {
        let answers = Answers::default().refuse_subscribe(USAGE_UPSTREAM, errno);
        assert_refused(
            device().open_then(Ok(answers)),
            WAIT_FOR_DEVICE,
            SessionState::DriverAbsent,
        );
    }
}

#[test]
fn a_device_without_exclusive_caps_is_an_error_not_held() {
    let caps = capabilities("v4l2 loopback", LABEL, true, true);
    let script = device().open_then(Ok(Answers::default().capabilities(caps)));
    let shared = assert_refused(script, RESTART, SessionState::NotFeeding);
    assert_eq!(shared.count(|call| matches!(call, Call::SetFormat(_))), 0);
}

#[test]
fn a_first_descriptor_in_the_image_role_is_closed_and_retried() {
    let script = device().open_then(Ok(Answers::default().image_role()));
    let (mut camera, shared) = camera(script);
    assert_eq!(camera.start(), Ok(()));
    let log = shared.log();
    assert_eq!(
        log[..9],
        [
            Call::Labelled,
            Call::Open(10),
            Call::Capabilities(0),
            Call::SetFormat(0),
            Call::CaptureFormat(0),
            Call::Close(0),
            Call::Open(10),
            Call::Capabilities(1),
            Call::SetFormat(1),
        ]
    );
    assert!(log.contains(&Call::Control(1, CID_TIMEOUT, 333)));
}

/// A descriptor that took the image role is closed with nothing written to
/// the device through it: the role is proven before any control.
#[test]
fn a_descriptor_in_the_image_role_writes_no_control() {
    let script = device().open_then(Ok(Answers::default().image_role()));
    let (mut camera, shared) = camera(script);
    assert_eq!(camera.start(), Ok(()));
    let log = shared.log();
    let closed = log.iter().position(|call| *call == Call::Close(0)).unwrap();
    assert!(
        log[..closed]
            .iter()
            .all(|call| !matches!(call, Call::Control(..))),
        "{log:?}"
    );
    assert!(log.iter().all(|call| !matches!(call, Call::Control(0, ..))));
}

#[test]
fn a_second_descriptor_in_the_image_role_is_held() {
    let script = device()
        .open_then(Ok(Answers::default().image_role()))
        .open_then(Ok(Answers::default().image_role()));
    let shared = assert_held(script);
    assert_eq!(shared.count(|call| matches!(call, Call::Open(_))), 2);
    assert_eq!(shared.count(arming), 0);
}

#[test]
fn a_failed_image_load_uses_the_flag_up_and_writes_nothing() {
    let failing_image: [Result<Answers, Errno>; 3] = [
        Ok(Answers {
            load_image: Some(Errno(libc::EIO)),
            ..Answers::default()
        }),
        Ok(Answers::default().set_format(Err(Errno(libc::EBUSY)))),
        Err(Errno(libc::EBUSY)),
    ];
    for image in failing_image {
        let script = device().open_then(Ok(Answers::default())).open_then(image);
        let shared = assert_refused(script, RESTART, SessionState::NotFeeding);
        let log = shared.log();
        let flag = log
            .iter()
            .position(|call| *call == Call::Control(0, CID_TIMEOUT_IMAGE_IO, 1))
            .unwrap();
        // After the flag: the image's open, then one use-up open that sets
        // the format, while the writer still holds its own.
        let use_up = log
            .iter()
            .rposition(|call| *call == Call::Open(10))
            .unwrap();
        assert!(use_up > flag + 1, "{log:?}");
        let Call::SetFormat(used) = log[use_up + 1] else {
            panic!("the use-up open sets no format: {log:?}");
        };
        assert_eq!(
            log[use_up + 2..],
            [Call::Close(used), Call::Close(0)],
            "{log:?}"
        );
        assert_eq!(shared.count(|call| matches!(call, Call::Subscribe(..))), 0);
    }
}

#[test]
fn a_module_refusing_both_event_ids_is_driver_absent() {
    let answers = Answers::default()
        .refuse_subscribe(USAGE_UPSTREAM, libc::EINVAL)
        .refuse_subscribe(USAGE_UBUNTU, libc::EINVAL);
    assert_refused(
        device().open_then(Ok(answers)),
        WAIT_FOR_DEVICE,
        SessionState::DriverAbsent,
    );
}

#[test]
fn an_upstream_module_refusing_the_ubuntu_id_still_feeds() {
    let answers = Answers::default().refuse_subscribe(USAGE_UBUNTU, libc::EINVAL);
    let (mut camera, _shared) = feeding_with(answers);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
}

#[test]
fn an_ubuntu_module_refusing_the_upstream_id_still_feeds() {
    let answers = Answers::default().refuse_subscribe(USAGE_UPSTREAM, libc::EINVAL);
    let (mut camera, _shared) = feeding_with(answers);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
}

#[test]
fn a_subscribe_error_other_than_einval_is_an_error() {
    let answers = Answers::default().refuse_subscribe(USAGE_UBUNTU, libc::EIO);
    assert_refused(
        device().open_then(Ok(answers)),
        RESTART,
        SessionState::NotFeeding,
    );
}

#[test]
fn a_device_gone_during_the_take_is_driver_absent() {
    for errno in [libc::ENODEV, libc::ENXIO] {
        let answers = Answers::default().set_format(Err(Errno(errno)));
        assert_refused(
            device().open_then(Ok(answers)),
            WAIT_FOR_DEVICE,
            SessionState::DriverAbsent,
        );
    }
}

#[test]
fn a_device_gone_when_keep_format_is_cleared_is_driver_absent() {
    for errno in [libc::ENODEV, libc::ENXIO] {
        let answers = Answers {
            control: Some((CID_KEEP_FORMAT, Errno(errno))),
            ..Answers::default()
        };
        let shared = assert_refused(
            device().open_then(Ok(answers)),
            WAIT_FOR_DEVICE,
            SessionState::DriverAbsent,
        );
        assert_eq!(shared.count(|call| matches!(call, Call::SetFormat(_))), 1);
        assert_eq!(
            shared.count(|call| matches!(call, Call::CaptureFormat(_))),
            1
        );
        assert_eq!(shared.count(arming), 0);
    }
}

#[test]
fn a_failure_at_any_step_writes_nothing_and_closes_every_node() {
    let eio = Errno(libc::EIO);
    let failures: Vec<(&str, Answers)> = vec![
        (
            "querycap",
            Answers {
                capabilities: Some(Err(eio)),
                ..Answers::default()
            },
        ),
        (
            "keep_format",
            Answers {
                control: Some((CID_KEEP_FORMAT, eio)),
                ..Answers::default()
            },
        ),
        ("s_fmt", Answers::default().set_format(Err(eio))),
        (
            "enum_fmt",
            Answers {
                capture_format: VecDeque::from([Err(eio)]),
                ..Answers::default()
            },
        ),
        (
            "sustain_framerate",
            Answers {
                control: Some((CID_SUSTAIN_FRAMERATE, eio)),
                ..Answers::default()
            },
        ),
        (
            "timeout",
            Answers {
                control: Some((CID_TIMEOUT, eio)),
                ..Answers::default()
            },
        ),
        (
            "timeout_image_io",
            Answers {
                control: Some((CID_TIMEOUT_IMAGE_IO, eio)),
                ..Answers::default()
            },
        ),
        (
            "s_parm",
            Answers {
                interval: Some(eio),
                ..Answers::default()
            },
        ),
        (
            "subscribe",
            Answers::default().refuse_subscribe(USAGE_UPSTREAM, libc::EIO),
        ),
    ];
    for (step, answers) in failures {
        let shared = assert_refused(
            device().open_then(Ok(answers)),
            RESTART,
            SessionState::NotFeeding,
        );
        // The controls only ever take Garim's values.
        for call in shared.log() {
            if let Call::Control(_, id, value) = call {
                let expected = match id {
                    CID_SUSTAIN_FRAMERATE | CID_KEEP_FORMAT => 0,
                    CID_TIMEOUT => 333,
                    _ => 1,
                };
                assert_eq!(value, expected, "{step}");
            }
        }
    }
}

// --- sending ---------------------------------------------------------------------

#[test]
fn a_send_while_stopped_tries_nothing() {
    let (mut camera, shared) = camera(device().open_then(held()).helper_holds(false));
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::NotFeeding));
    assert!(shared.log().is_empty(), "{:?}", shared.log());
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    shared.clear();
    for _ in 0..3 {
        assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::NotFeeding));
    }
    assert!(shared.log().is_empty(), "{:?}", shared.log());
}

#[test]
fn a_start_that_succeeds_leaves_not_feeding_until_a_frame_is_sent() {
    let (mut camera, _shared) = started(device());
    with_answers(&camera, |answers| {
        answers.queues.push_back(Err(Errno(libc::EIO)));
    });
    assert_eq!(send_neutral(&mut camera), Err(RETRY));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.signals().session(), SessionState::Owner);
}

#[test]
fn nothing_to_send_writes_nothing() {
    let (mut camera, shared) = started(device());
    assert_eq!(camera.send_with(|_| None), Ok(SendOutcome::NothingToSend));
    assert_eq!(shared.writes(), 0);
}

/// The stub of issue #327: a frame sent is never sent again.
#[test]
fn the_linux_transport_never_resends() {
    let (mut camera, shared) = started(device());
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    shared.clear();
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(shared.writes(), 0);
}

#[test]
fn a_foreign_proof_is_fatal() {
    let (mut camera, shared) = started(device());
    // Leaked: only a `'static` proof coerces to the closure's lifetime.
    let size = FrameSize::new(WIDTH as u32, HEIGHT as u32).unwrap();
    let other: &'static mut FrameBuffer = Box::leak(Box::new(
        FrameBuffer::new(PixelFormat::Bgra8, size).unwrap(),
    ));
    let refused = camera.send_with(move |_| neutral(OutputLoan::new(other.frame_mut())));
    assert_eq!(refused, Err(FATAL));
    assert_eq!(shared.writes(), 0);
}

#[test]
fn the_bytes_written_are_exactly_the_proofs_conversion() {
    let (mut camera, shared) = started(device());
    let pixel = [0x10, 0x80, 0xF0, 0xFF];
    assert_eq!(
        send_picture(&mut camera, &mut picture(pixel)),
        Ok(SendOutcome::Sent)
    );
    assert_eq!(*shared.written.borrow(), converted(pixel));
}

#[test]
fn the_second_frame_written_is_the_second_frames_conversion() {
    let (mut camera, shared) = started(device());
    assert_eq!(
        send_picture(&mut camera, &mut picture([0, 0, 255, 255])),
        Ok(SendOutcome::Sent)
    );
    assert_eq!(
        send_picture(&mut camera, &mut picture([255, 0, 0, 255])),
        Ok(SendOutcome::Sent)
    );
    assert_eq!(*shared.written.borrow(), converted([255, 0, 0, 255]));
}

#[test]
fn a_frame_that_does_not_convert_writes_and_queues_nothing() {
    let (mut camera, shared) = started(device());
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    // A buffer of the wrong size makes the conversion refuse; it still
    // holds an older frame.
    camera.yuyv = vec![0xAA; YUYV_LEN - 2].into_boxed_slice();
    shared.clear();
    assert_eq!(send_neutral(&mut camera), Err(RETRY));
    assert_eq!(shared.writes(), 0);
}

#[test]
fn a_panicking_make_writes_nothing_and_the_next_frame_is_sent() {
    let (mut camera, shared) = started(device());
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        camera.send_with(|_| -> Option<Published<'_>> { panic!("the cover fails") })
    }));
    assert!(panicked.is_err());
    assert_eq!(shared.writes(), 0);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(shared.queued(), [0]);
}

/// The colours of five frames, each telling its conversion apart.
const FIVE: [[u8; 4]; 5] = [
    [0, 0, 255, 255],
    [0, 255, 0, 255],
    [255, 0, 0, 255],
    [255, 255, 0, 255],
    [0, 255, 255, 255],
];

#[test]
fn frames_go_to_the_buffers_in_a_cycle_each_filled_before_it_is_queued() {
    let (mut camera, shared) = feeding_with(Answers::default().grant(3));
    let mut expected = Vec::new();
    for (sent, pixel) in FIVE.into_iter().enumerate() {
        let mut frame = picture(pixel);
        assert_eq!(send_picture(&mut camera, &mut frame), Ok(SendOutcome::Sent));
        let index = u32::try_from(sent % 3).unwrap();
        let bytes = converted(pixel);
        expected.push(Call::Fill(0, index, YUYV_LEN, checksum(&bytes)));
        expected.push(Call::Queue(0, index));
    }
    assert_eq!(shared.frame_calls(), expected);
}

/// A queue error means Garim's own buffer state is wrong; a new take
/// resets it.
#[test]
fn a_queue_error_loses_the_device_and_the_next_start_takes_again() {
    let (mut camera, shared) = started(device());
    with_answers(&camera, |answers| {
        answers.queues.push_back(Err(Errno(libc::EINVAL)));
    });
    assert_eq!(send_neutral(&mut camera), Err(RETRY));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    assert_eq!(shared.open.get(), 0, "the descriptor is closed");
    shared.clear();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::NotFeeding));
    assert!(shared.log().is_empty(), "no take inside a send");
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(shared.log()[..2], [Call::Labelled, Call::Open(10)]);
    // Node 1 was the first take's image descriptor.
    assert!(shared.log().contains(&Call::StartStream(2)), "a full take");
    shared.clear();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(shared.queued(), [0]);
}

#[test]
fn a_queue_error_then_a_held_device_is_wait_for_device_not_absent() {
    let (mut camera, _shared) = started(device().helper_holds(false));
    with_answers(&camera, |answers| {
        answers.queues.push_back(Err(Errno(libc::EINVAL)));
    });
    assert_eq!(send_neutral(&mut camera), Err(RETRY));
    camera.nodes.opens.push_back(held());
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
}

#[test]
fn a_fill_error_loses_the_device() {
    let (mut camera, shared) = started(device());
    with_answers(&camera, |answers| {
        answers.fills.push_back(Err(Errno(libc::EIO)));
    });
    assert_eq!(send_neutral(&mut camera), Err(RETRY));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(shared.open.get(), 0, "the descriptor is closed");
    assert!(shared.queued().is_empty(), "{:?}", shared.log());
}

#[test]
fn a_new_take_with_fewer_buffers_starts_again_at_buffer_zero() {
    let script = device()
        .open_then(Ok(Answers::default().grant(8)))
        .open_then(Ok(Answers::default().grant(2)));
    let (mut camera, shared) = started(script);
    for _ in 0..5 {
        assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    }
    with_answers(&camera, |answers| {
        answers.queues.push_back(Err(Errno(libc::EIO)));
    });
    assert_eq!(send_neutral(&mut camera), Err(RETRY));
    assert_eq!(camera.start(), Ok(()));
    shared.clear();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(shared.queued(), [0], "{:?}", shared.log());
}

#[test]
fn a_device_that_went_is_driver_absent() {
    for errno in [libc::ENODEV, libc::ENXIO] {
        let (mut camera, shared) = started(device());
        with_answers(&camera, |answers| {
            answers.queues.push_back(Err(Errno(errno)))
        });
        assert_eq!(send_neutral(&mut camera), Err(WAIT_FOR_DEVICE));
        assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
        assert_eq!(camera.signals().readers(), ReaderCount::Known(0));
        assert_eq!(shared.open.get(), 0);
        assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::NotFeeding));
    }
}

#[test]
fn stop_closes_and_makes_the_session_not_feeding() {
    let (mut camera, shared) = started(device());
    with_answers(&camera, |answers| {
        answers.events.push_back(Ok(Some(Event {
            kind: USAGE_UPSTREAM,
            count: 1,
        })))
    });
    send_neutral(&mut camera).unwrap();
    camera.stop();
    assert_eq!(shared.open.get(), 0);
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::NotFeeding));
}

// --- the signals -------------------------------------------------------------------

/// Every session and readers write of a start and a send, in order.
#[test]
fn signals_are_written_in_order() {
    use ReaderCount::{Known, Unknown};
    use SessionState::{DriverAbsent, NotFeeding, Owner};
    use Written::{Readers, Session};
    let mut script = device().helper_holds(false);
    script.names.clear();
    let (mut camera, _shared) = camera(script);
    let signals = camera.signals();
    assert_eq!(signals.take_written(), [], "a new camera writes nothing");
    assert_eq!(signals.session(), SessionState::NotStarted);
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    let absent = [
        Session(NotFeeding),
        Session(DriverAbsent),
        Readers(Known(0)),
    ];
    assert_eq!(signals.take_written(), absent, "absent");
    camera.nodes.names = vec![(10, b"Garim Camera\n")];
    camera.nodes.opens.push_back(held());
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    let tried = [Session(NotFeeding), Readers(Unknown)];
    assert_eq!(signals.take_written(), tried, "held");
    let caps = capabilities("v4l2 loopback", LABEL, true, true);
    camera
        .nodes
        .opens
        .push_back(Ok(Answers::default().capabilities(caps)));
    assert_eq!(camera.start(), Err(RESTART));
    assert_eq!(signals.take_written(), tried, "another refusal");
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(signals.take_written(), tried, "owner");
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(signals.take_written(), [], "start while feeding");
    send_neutral(&mut camera).unwrap();
    assert_eq!(signals.take_written(), [Session(Owner)], "first frame");
    send_neutral(&mut camera).unwrap();
    assert_eq!(signals.take_written(), [], "a later frame");
    with_answers(&camera, |answers| {
        answers.events.push_back(usage(USAGE_UPSTREAM, 1));
    });
    send_neutral(&mut camera).unwrap();
    assert_eq!(signals.take_written(), [Readers(Known(1))], "usage event");
    with_answers(&camera, |answers| {
        answers.queues.push_back(Err(Errno(libc::EINVAL)))
    });
    assert_eq!(send_neutral(&mut camera), Err(RETRY));
    assert_eq!(signals.take_written(), tried, "queue EINVAL");
    assert_eq!(camera.start(), Ok(()));
    send_neutral(&mut camera).unwrap();
    assert_eq!(signals.take_written(), [tried[0], tried[1], Session(Owner)]);
    with_answers(&camera, |answers| {
        answers.queues.push_back(Err(Errno(libc::ENODEV)))
    });
    assert_eq!(send_neutral(&mut camera), Err(WAIT_FOR_DEVICE));
    let gone = [Session(DriverAbsent), Readers(Known(0))];
    assert_eq!(signals.take_written(), gone, "queue ENODEV");
    camera.stop();
    assert_eq!(signals.take_written(), tried, "stop");
}

/// The readers of an absent pass do not outlive a later take.
#[test]
fn a_take_after_an_absent_pass_makes_the_readers_unknown() {
    let mut script = device();
    script.names.clear();
    let (mut camera, _shared) = camera(script);
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.signals().readers(), ReaderCount::Known(0));
    camera.nodes.names = vec![(10, b"Garim Camera\n")];
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
}

// --- this system's transport -------------------------------------------------------

fn size(width: u32, height: u32) -> FrameSize {
    FrameSize::new(width, height).unwrap()
}

#[test]
fn system_camera_refuses_a_size_other_than_1280x720() {
    assert!(system_camera(size(1280, 720)).is_ok());
    for (width, height) in [(640, 480), (1920, 1080), (720, 1280)] {
        assert_eq!(
            system_camera(size(width, height)).map(drop),
            Err(FATAL),
            "{width}x{height}"
        );
    }
}

#[test]
fn system_camera_is_the_loopback_writer_on_linux() {
    let camera: crate::SystemCamera = crate::system_camera(size(1280, 720)).unwrap();
    let loopback: &LoopbackCamera = &camera;
    assert_eq!(loopback.signals().session(), SessionState::NotStarted);
}

// --- the usage event -------------------------------------------------------------

fn readers_after(events: &[Result<Option<Event>, Errno>]) -> ReaderCount {
    let (mut camera, _shared) = started(device());
    with_answers(&camera, |answers| {
        answers.events.extend(events.iter().copied())
    });
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    camera.signals().readers()
}

fn usage(kind: u32, count: u32) -> Result<Option<Event>, Errno> {
    Ok(Some(Event { kind, count }))
}

#[test]
fn a_usage_count_of_zero_is_no_reader_and_any_other_one() {
    assert_eq!(
        readers_after(&[usage(USAGE_UPSTREAM, 0)]),
        ReaderCount::Known(0)
    );
    assert_eq!(
        readers_after(&[usage(USAGE_UPSTREAM, 1)]),
        ReaderCount::Known(1)
    );
    assert_eq!(
        readers_after(&[usage(USAGE_UBUNTU, 1)]),
        ReaderCount::Known(1)
    );
    assert_eq!(
        readers_after(&[usage(USAGE_UPSTREAM, 3)]),
        ReaderCount::Known(1)
    );
    assert_eq!(readers_after(&[]), ReaderCount::Unknown);
}

#[test]
fn an_event_under_both_ids_gives_one_reader_value() {
    let both = [usage(USAGE_UPSTREAM, 1), usage(USAGE_UBUNTU, 1)];
    assert_eq!(readers_after(&both), ReaderCount::Known(1));
    let newest_last = [usage(USAGE_UPSTREAM, 1), usage(USAGE_UBUNTU, 0)];
    assert_eq!(readers_after(&newest_last), ReaderCount::Known(0));
}

#[test]
fn another_event_type_is_ignored() {
    let other = [usage(0x0000_0003, 1), Err(Errno(libc::EIO))];
    assert_eq!(readers_after(&other), ReaderCount::Unknown);
}

#[test]
fn no_more_than_four_events_are_read_per_send() {
    let (mut camera, shared) = started(device());
    with_answers(&camera, |answers| answers.events.extend([usage(3, 1); 6]));
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(shared.count(|call| matches!(call, Call::NextEvent(_))), 4);
}

#[test]
fn image_fits_takes_the_picture_or_whole_pages_more() {
    for length in [1_843_200, 1_851_392, 1_900_544] {
        assert!(image_fits(length, YUYV_LEN), "{length}");
    }
    assert!(!image_fits(1_843_199, YUYV_LEN));
}

// --- the log -------------------------------------------------------------------

#[test]
fn a_repeated_refusal_is_warned_once() {
    let mut script = device();
    script.names.clear();
    let (mut camera, _shared) = camera(script);
    let ((), warnings) = count_warnings(|| {
        for _ in 0..3 {
            assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
        }
    });
    assert_eq!(warnings, 1);
}

#[test]
fn a_different_refusal_with_the_same_recovery_is_warned() {
    let mut script = device();
    script.names.clear();
    let (mut camera, _shared) = camera(script);
    let ((), warnings) = count_warnings(|| {
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
        camera.nodes.names = vec![(10, b"Garim Camera\n")];
        let caps = capabilities("uvcvideo", LABEL, true, false);
        camera
            .nodes
            .opens
            .push_back(Ok(Answers::default().capabilities(caps)));
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    });
    assert_eq!(warnings, 2);
}

/// The take clears the refusal remembered for the log; the device going
/// while feeding stops the camera without `stop`, so only the take's
/// clearing lets the same refusal be warned again.
#[test]
fn a_refusal_after_a_take_is_warned_again() {
    let mut script = device();
    script.names.clear();
    let (mut camera, _shared) = camera(script);
    let ((), warnings) = count_warnings(|| {
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
        camera.nodes.names = vec![(10, b"Garim Camera\n")];
        assert_eq!(camera.start(), Ok(()));
        with_answers(&camera, |answers| {
            answers.queues.push_back(Err(Errno(libc::ENODEV)))
        });
        assert_eq!(send_neutral(&mut camera), Err(WAIT_FOR_DEVICE));
        camera.nodes.names.clear();
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    });
    assert_eq!(warnings, 2);
}

/// The host takes again on every pass while a queue fails: the same
/// `errno` is warned once, until a frame is sent; neither the loss nor the
/// take clears it.
#[test]
fn a_repeated_queue_error_is_warned_once() {
    /// One frame whose queue fails with `errno`, then the host's next take.
    fn fail_next(camera: &mut Camera<Scripted>, errno: i32) {
        with_answers(camera, |answers| {
            answers.queues.push_back(Err(Errno(errno)));
        });
        assert_eq!(send_neutral(camera), Err(RETRY));
        assert_eq!(camera.start(), Ok(()));
    }
    let (mut camera, _shared) = started(device());
    let ((), warnings) = count_warnings(|| {
        for _ in 0..3 {
            fail_next(&mut camera, libc::EIO);
        }
    });
    assert_eq!(warnings, 1, "the same errno, warned once");
    let ((), warnings) = count_warnings(|| fail_next(&mut camera, libc::EINVAL));
    assert_eq!(warnings, 1, "another errno");
    let ((), warnings) = count_warnings(|| {
        assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
        fail_next(&mut camera, libc::EINVAL);
    });
    assert_eq!(warnings, 1, "after a frame was sent");
    let ((), warnings) = count_warnings(|| {
        camera.stop();
        assert_eq!(camera.start(), Ok(()));
        fail_next(&mut camera, libc::EINVAL);
    });
    assert_eq!(warnings, 1, "after a stop");
}

#[test]
fn the_held_state_is_logged_when_it_begins_and_ends() {
    let script = device()
        .open_then(held())
        .open_then(held())
        .helper_holds(false);
    let (mut camera, shared) = camera(script);
    let ((), logged) = count_logs(|| {
        for _ in 0..2 {
            assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
        }
        assert_eq!(camera.start(), Ok(()));
        assert_eq!(camera.start(), Ok(()));
    });
    assert_eq!(logged.infos, 3, "held begins, held ends, the take");
    assert_eq!(logged.warnings, 0);
    assert_eq!(
        shared.version_reads.get(),
        1,
        "read on the take only: not while held, not when already feeding"
    );
}

// --- the module's version ------------------------------------------------------

#[test]
fn the_version_is_what_the_file_holds_less_one_newline() {
    assert_eq!(version("0.15.3\n"), version("0.15.3"));
    assert_eq!(version("0.15.3\n").to_string(), "0.15.3");
    let long = "v0.15.4-13-gd4af902-dirty";
    assert_eq!(version(&format!("{long}\n")).to_string(), long);
    assert_eq!(version("0.15.3\n\n").to_string(), "0.15.3\\n");
    assert_eq!(version("").to_string(), "");
    assert_ne!(version("0.15.3"), version("0.15.4"));
    assert_ne!(version("0.15.3"), version("0.15.30"));
}

/// Only the bytes read are the version: a buffer that held something else
/// past them reads as the same version.
#[test]
fn the_version_ignores_what_the_buffer_held_past_it() {
    assert_eq!(version_in([0xAA; 64], b"0.15.3\n"), version("0.15.3\n"));
    let full = ModuleVersion::new([b'9'; 64], 64);
    assert_eq!(full.to_string().len(), 64);
}

/// A file longer than the buffer is cut at 64 bytes.
#[test]
fn a_length_past_the_buffer_is_cut_at_64() {
    assert_eq!(
        ModuleVersion::new([b'9'; 64], 65),
        ModuleVersion::new([b'9'; 64], 64)
    );
    assert_eq!(
        ModuleVersion::new([b'9'; 64], usize::MAX).to_string().len(),
        64
    );
}

#[test]
fn an_odd_version_is_shown_escaped() {
    let shown = version_in([0; 64], b"0.15\0 3\xe9\x1b").to_string();
    assert_eq!(shown, "0.15\\x00 3\\xe9\\x1b");
    assert!(
        shown
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ')
    );
}

/// One take after another, each after a `stop`: the line is at `info`
/// exactly when the version read differs from the last one logged there.
/// A set of versions seen would give 1, 1, 2, 2, ...; a read error never
/// logged would give ..., 3, 3.
#[test]
fn a_take_logs_the_version_at_info_only_when_it_changes() {
    let script = device()
        .version_then(Ok(version("0.15.3\n")))
        .version_then(Ok(version("0.15.3\n")))
        .version_then(Ok(version("0.15.4\n")))
        .version_then(Ok(version("0.15.3\n")))
        .version_then(Err(Errno(libc::EACCES)))
        .version_then(Ok(version("0.15.3\n")));
    let (mut camera, _shared) = camera(script);
    let mut infos = Vec::new();
    for _ in 0..6 {
        let ((), logged) = count_logs(|| {
            assert_eq!(camera.start(), Ok(()));
            camera.stop();
        });
        assert_eq!(logged.warnings, 0);
        assert_eq!(logged.versioned, logged.infos, "every take line names it");
        infos.push(infos.last().copied().unwrap_or(0) + logged.infos);
    }
    assert_eq!(infos, [1, 1, 2, 3, 4, 5]);
}

#[test]
fn stop_then_start_on_the_same_version_logs_at_debug() {
    let (mut camera, _shared) = camera(device());
    let ((), first) = count_logs(|| assert_eq!(camera.start(), Ok(())));
    camera.stop();
    let ((), second) = count_logs(|| assert_eq!(camera.start(), Ok(())));
    assert_eq!((first.infos, second.infos), (1, 0));
}

/// The warning carries the version, read once in the call that refused.
#[test]
fn a_refused_take_logs_its_version() {
    let answers = Answers::default()
        .refuse_subscribe(USAGE_UPSTREAM, libc::EINVAL)
        .refuse_subscribe(USAGE_UBUNTU, libc::EINVAL);
    let (mut camera, shared) = camera(device().open_then(Ok(answers)));
    let ((), logged) = count_logs(|| assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE)));
    assert_eq!((logged.warnings, logged.infos), (1, 0));
    assert_eq!(logged.versioned, 1);
    assert_eq!(shared.version_reads.get(), 1);
}

#[test]
fn an_unreadable_version_does_not_stop_the_take() {
    let script = device().version_then(Err(Errno(libc::ENOENT)));
    let (mut camera, _shared) = camera(script);
    let ((), logged) = count_logs(|| assert_eq!(camera.start(), Ok(())));
    assert_eq!(
        (logged.infos, logged.versioned),
        (1, 1),
        "the errno is shown"
    );
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
}

// --- allocation ----------------------------------------------------------------

/// The paths of the real nodes are built on the stack: the longest number
/// a node can have reads and opens nothing and allocates nothing.
#[test]
fn the_real_nodes_build_their_paths_without_allocating() {
    let mut nodes = RealNodes::new(None);
    let (label, allocations) = allocations_in(|| RealNodes::label_is(u32::MAX, LABEL));
    assert_eq!(label, Err(Errno(libc::ENOENT)));
    assert_eq!(allocations, 0);
    let (opened, allocations) = allocations_in(|| nodes.open(u32::MAX).err());
    assert_eq!(opened, Some(Errno(libc::ENOENT)));
    assert_eq!(allocations, 0);
}

/// In the steady state: the first frame's `Owner` write happens before the
/// count. The test-only recorder of signal writes pushes into a `Vec`, so
/// the measured send reads events of another kind (the drain runs, no
/// signal is written); in a shipped build a signal write is an atomic
/// store.
#[test]
fn a_send_while_feeding_allocates_nothing() {
    let (mut camera, _shared) = started(device());
    send_neutral(&mut camera).unwrap();
    with_answers(&camera, |answers| {
        answers.events.reserve(2);
        answers.events.extend([usage(3, 1), usage(3, 0)]);
    });
    let mut frame = picture([1, 2, 3, 255]);
    let (sent, allocations) = allocations_in(|| send_picture(&mut camera, &mut frame));
    assert_eq!(sent, Ok(SendOutcome::Sent));
    assert_eq!(allocations, 0);
}

#[test]
fn a_send_while_stopped_allocates_nothing() {
    let (mut camera, _shared) = camera(device().open_then(held()).helper_holds(false));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    let (outcome, allocations) = allocations_in(|| send_neutral(&mut camera));
    assert_eq!(outcome, Ok(SendOutcome::NotFeeding));
    assert_eq!(allocations, 0);
}

// --- resting while the camera helper holds the device -------------------------

/// A camera whose first take finds the device held by a writer (the open
/// succeeds, `S_FMT` is busy), with the helper's lock read as `holds`.
fn held_with_lock(holds: bool) -> (Camera<Scripted>, Rc<Shared>) {
    camera(device().open_then(held()).helper_holds(holds))
}

/// A camera that rests: its first start found the device held with the
/// helper's lock held. The log and the signals' record are cleared.
fn resting() -> (Camera<Scripted>, Rc<Shared>) {
    let (mut camera, shared) = held_with_lock(true);
    assert_eq!(camera.start(), Ok(()));
    assert!(matches!(camera.state, State::Resting));
    shared.clear();
    shared.probes.set(0);
    camera.signals().take_written();
    (camera, shared)
}

#[test]
fn a_device_held_by_the_helper_starts_resting() {
    use ReaderCount::Known;
    use SessionState::{NotFeeding, Owner};
    use Written::{Readers, Session};
    let (mut camera, shared) = held_with_lock(true);
    let signals = camera.signals();
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(signals.session(), SessionState::Owner);
    assert_eq!(signals.readers(), ReaderCount::Known(0));
    let written = [Session(NotFeeding), Session(Owner), Readers(Known(0))];
    assert_eq!(signals.take_written(), written);
    assert_nothing_written_and_closed(&shared);
    assert_eq!(shared.probes.get(), 1);
    assert!(camera.held.is_none(), "resting is not held");
}

#[test]
fn a_device_held_by_another_writer_is_not_resting() {
    let (mut camera, shared) = held_with_lock(false);
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    assert!(matches!(camera.state, State::Stopped));
    assert_eq!(shared.probes.get(), 1);
}

/// The helper's camera carries no lock (`LoopbackCamera::for_helper`), so
/// its probe reads free: a held take is a wait, and `held()` says so.
#[test]
fn a_held_take_whose_probe_reads_free_waits_for_the_device() {
    let (mut camera, _shared) = held_with_lock(false);
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert!(camera.held.is_some());
}

/// A refusal at the opener limit opened nothing, so no close woke the
/// helper: not a rest, and the lock is not even probed.
#[test]
fn a_take_held_at_the_opener_limit_does_not_rest() {
    let script = device().open_then(Err(Errno(libc::EBUSY)));
    let (mut camera, shared) = camera(script.helper_holds(true));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(shared.probes.get(), 0);
    assert!(matches!(camera.state, State::Stopped));
}

/// The image-role reopen opened and closed once before its second open
/// met the opener limit: that close wakes the helper, so it rests.
#[test]
fn a_take_held_at_the_limit_after_an_image_role_reopen_rests() {
    let script = device()
        .open_then(Ok(Answers::default().image_role()))
        .open_then(Err(Errno(libc::EBUSY)))
        .helper_holds(true);
    let (mut camera, shared) = camera(script);
    assert_eq!(camera.start(), Ok(()));
    assert!(matches!(camera.state, State::Resting));
    assert_eq!(shared.probes.get(), 1);
}

#[test]
fn entering_rest_follows_an_open_and_close_of_the_node() {
    let (mut camera, shared) = held_with_lock(true);
    assert_eq!(camera.start(), Ok(()));
    let log = shared.log();
    let opened = log.iter().position(|call| *call == Call::Open(10));
    let closed = log.iter().position(|call| *call == Call::Close(0));
    assert!(opened.is_some() && opened < closed, "{log:?}");
    assert_eq!(shared.open.get(), 0);
}

#[test]
fn a_start_while_the_helper_still_holds_writes_no_signal_and_opens_nothing() {
    let (mut camera, shared) = resting();
    let ((), logged) = count_logs(|| assert_eq!(camera.start(), Ok(())));
    assert_eq!(camera.signals().take_written(), []);
    assert_eq!(shared.log(), []);
    assert_eq!(shared.probes.get(), 1);
    assert_eq!((logged.infos, logged.warnings), (0, 0));
}

#[test]
fn a_resting_start_opens_no_node_however_many_passes() {
    let (mut camera, shared) = resting();
    for _ in 0..100 {
        assert_eq!(camera.start(), Ok(()));
    }
    assert_eq!(shared.log(), []);
    assert_eq!(shared.probes.get(), 100);
    assert_eq!(camera.signals().session(), SessionState::Owner);
}

#[test]
fn a_start_after_the_helper_let_go_writes_not_feeding_then_takes() {
    use SessionState::NotFeeding;
    use Written::{Readers, Session};
    let (mut camera, shared) = resting();
    camera.nodes.holding = Some(false);
    assert_eq!(camera.start(), Ok(()));
    let written = [Session(NotFeeding), Readers(ReaderCount::Unknown)];
    assert_eq!(camera.signals().take_written(), written);
    assert!(matches!(camera.state, State::Feeding { .. }));
    assert_eq!(shared.log()[..2], [Call::Labelled, Call::Open(10)]);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.signals().session(), SessionState::Owner);
}

/// The lock reads free without the helper's own release: a helper that
/// died, whose lock the kernel freed with its descriptors.
#[test]
fn a_helper_that_died_while_holding_is_followed_by_a_take() {
    let (mut camera, _shared) = resting();
    camera.nodes.holding = Some(false);
    assert_eq!(camera.start(), Ok(()));
    assert!(matches!(camera.state, State::Feeding { .. }));
}

#[test]
fn a_foreign_writer_after_the_helper_let_go_reads_held() {
    let (mut camera, shared) = resting();
    camera.nodes.holding = Some(false);
    camera.nodes.opens.push_back(held());
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.signals().session(), SessionState::NotFeeding);
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    assert!(camera.held.is_some());
    assert!(matches!(camera.state, State::Stopped));
    assert_eq!(
        shared.probes.get(),
        2,
        "the resting probe, then the held take's"
    );
}

#[test]
fn a_driver_that_went_while_resting_reads_missing() {
    let (mut camera, _shared) = resting();
    camera.nodes.holding = Some(false);
    camera.nodes.names.clear();
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.signals().session(), SessionState::DriverAbsent);
    assert_eq!(camera.signals().readers(), ReaderCount::Known(0));
    assert!(matches!(camera.state, State::Stopped));
}

/// Rest clears the held state without its line, so another writer found
/// after it is logged again.
#[test]
fn a_writer_found_after_rest_is_logged_afresh() {
    let script = device()
        .open_then(held())
        .open_then(held())
        .open_then(held());
    let (mut camera, _shared) = camera(script);
    // Pass 1's take, pass 2's take, pass 3's resting probe; then sticky.
    camera.nodes.holding_next.extend([false, true, false]);
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.start(), Ok(()));
    assert!(matches!(camera.state, State::Resting));
    assert!(camera.held.is_none());
    let ((), logged) = count_logs(|| assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE)));
    assert_eq!((logged.infos, logged.warnings), (1, 0));
}

/// One line on entering rest; none while it lasts; none of "another
/// writer" at all.
#[test]
fn a_resting_start_logs_once() {
    let (mut camera, _shared) = held_with_lock(true);
    let ((), logged) = count_logs(|| {
        for _ in 0..5 {
            assert_eq!(camera.start(), Ok(()));
        }
    });
    assert_eq!((logged.infos, logged.warnings), (1, 0));
}

/// The helper let go, but its lock is held again when the take that
/// followed finds the device held: rest again, with its one line and no
/// "another writer" line.
#[test]
fn leaving_rest_into_a_held_take_with_the_lock_held_again_rests_again_without_a_writer_line() {
    let (mut camera, shared) = resting();
    camera.nodes.opens.push_back(held());
    // The resting probe reads free; the held take's probe reads held.
    camera.nodes.holding_next.extend([false, true]);
    let ((), logged) = count_logs(|| assert_eq!(camera.start(), Ok(())));
    assert!(matches!(camera.state, State::Resting));
    assert_eq!(shared.probes.get(), 2);
    assert_eq!(shared.count(|call| matches!(call, Call::Open(_))), 1);
    assert_eq!((logged.infos, logged.warnings), (1, 0));
}

#[test]
fn a_send_while_resting_writes_nothing_and_allocates_nothing() {
    let (mut camera, shared) = resting();
    let mut frame = picture([1, 2, 3, 255]);
    let (outcome, allocations) = allocations_in(|| send_picture(&mut camera, &mut frame));
    assert_eq!(outcome, Ok(SendOutcome::NotFeeding));
    assert_eq!(allocations, 0);
    assert_eq!(shared.log(), []);
    assert_eq!(shared.probes.get(), 0, "a send never probes");
    assert_eq!(camera.signals().take_written(), []);
}

#[test]
fn stop_from_resting_releases_nothing() {
    use Written::{Readers, Session};
    let (mut camera, shared) = resting();
    camera.stop();
    assert!(matches!(camera.state, State::Stopped));
    assert_eq!(shared.log(), []);
    let written = [
        Session(SessionState::NotFeeding),
        Readers(ReaderCount::Unknown),
    ];
    assert_eq!(camera.signals().take_written(), written);
}
