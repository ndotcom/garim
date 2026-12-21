// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows transport and reader watch against the real system: the
//! objects and their access, the frame writer stepped by a reader in the
//! test, the transport's outcomes, and the watch's worker. Every test uses
//! names with a tag unique to the process and the test, so tests run in
//! parallel and beside a host. No test sleeps: the watch's worker is held
//! after each turn by a hook that waits for the test (a `Gate`), its clock
//! is fixed by the test, and other waits go through a channel or a bounded
//! loop of yields. A test that needs one of the worker's own timeouts (one
//! second) waits for it through the gate.
//!
//! The access tests run checks on a thread that impersonates the process's
//! token at a lowered integrity level, and fail when that cannot be set up.
//! Set `GARIM_TEST_LEVELS=optional` only where a level cannot be made (a
//! process already below the level asked for); they then print "not shown"
//! instead. On the Windows test machines and on CI it stays unset. A
//! process (not a thread) below medium integrity is not made by these
//! tests: what the watch does there is `admit`'s pure rule, tested in
//! `watch_plan`, and is not shown on the system.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use garim_core::test_support::{fake_plan, fixed_generation};
use garim_core::{
    CaptureTime, Cover, CoverInput, FrameBuffer, FrameMut, FrameSize, OutputFrame, OutputLoan,
    PixelFormat, PolicyConfig, PolicyOutput, Recovery, Stage, StageError, compose,
};

use super::camera::{SectionCamera, product_registration};
use super::layout::{
    FRAMES_HEADER_SIZE, FRAMES_MAGIC, FRAMES_OFFSET_HOST_STATE, FRAMES_OFFSET_MAGIC,
    FRAMES_OFFSET_PUBLISHED, FRAMES_SECTION_SIZE, HOST_BEAT_PERIOD_MS, HOST_RUNNING, HOST_STARTING,
    HOST_STOPPING, READERS_HEADER_SIZE, READERS_MAGIC, READERS_OFFSET_HOST_BEAT,
    RECORD_OFFSET_HEARTBEAT, RECORD_SIZE, ReaderMemory, SLOT_HEADER_SIZE, SLOT_OFFSET_SEQUENCE,
    SLOT_OFFSET_STAMP, SLOT_SIZE, check_frames_header, slot_of,
};
use super::objects::{
    CreateError, Descriptors, FramesObject, Names, TableObjects, TransportMark, frames_sddl,
    hold_marks, readers_sddl, transport_started, wake_sddl,
};
use super::readers;
use super::registered::{Registered, ViewAnswer};
use super::sys::testing::registry;
use super::sys::testing::{
    ReadView, create_mutex, impersonate_anonymous, impersonate_at, map_read, normalised,
    open_event, owner_of, security_of,
};
use super::sys::{
    self, Created, Handle, MEDIUM_RID, PIXEL_BYTES, RegistrationKeys, RegistryRoot, SysError,
    TableView, View, Waited, open_section,
};
use super::watch::{self, Hook, PROCESS_WATCH, RegistrationCheck, Seams, Watch};
use super::watch_plan::{Turn, WAKE_TIMEOUT_MS, Woke};
use super::writer::FramesWriter;
use crate::VirtualCamera;
use crate::camera::{ReaderCount, SendOutcome, SessionState, Written};

const LOW_RID: u32 = 0x1000;
const FILE_MAP_READ: u32 = 4;
const FILE_MAP_WRITE: u32 = 2;
const EVENT_MODIFY_STATE: u32 = 2;
const READ_CONTROL: u32 = 0x0002_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;
const ERROR_ACCESS_DENIED: u32 = 5;
const SECTION_QUERY: u32 = 1;
/// A bound for waits on the worker thread: generous, never reached.
const BOUND: Duration = Duration::from_secs(10);

const FATAL: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Fatal,
};
const RESTART: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::Restart,
};
const WAIT_FOR_DEVICE: StageError = StageError {
    stage: Stage::Output,
    recovery: Recovery::WaitForDevice,
};

fn tag() -> String {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    format!(
        "t{}.{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

fn size() -> FrameSize {
    FrameSize::new(1280, 720).unwrap()
}

fn camera() -> SectionCamera {
    SectionCamera::with_tag(size(), &tag()).unwrap()
}

fn descriptors() -> Descriptors {
    Descriptors::for_user(&sys::user_sid().unwrap())
}

fn at(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// Yields until `done` or the bound; the result of `done` at the end.
fn wait_until(done: impl Fn() -> bool) -> bool {
    let start = Instant::now();
    while !done() {
        if start.elapsed() > BOUND {
            return false;
        }
        std::thread::yield_now();
    }
    true
}

/// The integrity level the test process runs at, printed by the access
/// tests so a run's report can name it.
fn print_level() {
    let level = match sys::integrity_rid() {
        Ok(0x3000..) => "high or above",
        Ok(0x2000..) => "medium",
        Ok(_) => "below medium",
        Err(_) => "unreadable",
    };
    println!("the test process runs at {level} integrity");
}

/// A reader opening `Frames` by name read-only, as the filter will.
struct FramesReader {
    _frames: Handle,
    frames: ReadView,
}

impl FramesReader {
    fn open(names: &Names) -> FramesReader {
        let frames = open_section(names.frames(), FILE_MAP_READ).unwrap();
        FramesReader {
            frames: map_read(&frames, FRAMES_SECTION_SIZE).unwrap(),
            _frames: frames,
        }
    }

    fn header(&self, offset: u32) -> u32 {
        self.frames.load_u32(offset as usize).unwrap()
    }

    fn sequence(&self, slot: u32) -> u32 {
        self.frames
            .load_u32(slot_at(slot) + SLOT_OFFSET_SEQUENCE as usize)
            .unwrap()
    }

    fn stamp(&self, slot: u32) -> u64 {
        self.frames
            .load_u64(slot_at(slot) + SLOT_OFFSET_STAMP as usize)
            .unwrap()
    }

    fn pixels(&self, slot: u32) -> Vec<u8> {
        let mut out = vec![0; PIXEL_BYTES];
        assert!(
            self.frames
                .copy_out(slot_at(slot) + SLOT_HEADER_SIZE as usize, &mut out)
        );
        out
    }
}

/// A reader opening `Readers` for writing and `Wake` to set, as the filter
/// will.
struct TableReader {
    _readers: Handle,
    table: TableView,
    wake: Handle,
}

impl TableReader {
    fn open(names: &Names) -> TableReader {
        let readers = open_section(names.readers(), FILE_MAP_WRITE).unwrap();
        TableReader {
            table: sys::map_table(&readers).unwrap(),
            _readers: readers,
            wake: open_event(names.wake(), EVENT_MODIFY_STATE).unwrap(),
        }
    }

    /// Claims record `record` with `token`, as a streaming filter does.
    fn claim(&self, record: u32, token: u32) {
        token_word(&self.table, record)
            .compare_exchange(0, token, Ordering::SeqCst, Ordering::SeqCst)
            .unwrap();
    }

    fn set_wake(&self) {
        sys::set(&self.wake).unwrap();
    }

    fn beat(&self) -> u32 {
        self.word(READERS_OFFSET_HOST_BEAT).load(Ordering::SeqCst)
    }

    fn word(&self, offset: u32) -> &AtomicU32 {
        self.table.word(offset as usize / 4).unwrap()
    }

    /// Counts record `record`'s heartbeat up, as a streaming filter does
    /// on each frame it delivers, so the record stays counted across time.
    fn beat_record(&self, record: u32) {
        let at = READERS_HEADER_SIZE + record * RECORD_SIZE + RECORD_OFFSET_HEARTBEAT;
        self.word(at).fetch_add(1, Ordering::SeqCst);
    }
}

fn token_word(table: &TableView, record: u32) -> &AtomicU32 {
    table
        .word(((READERS_HEADER_SIZE + record * RECORD_SIZE) / 4) as usize)
        .unwrap()
}

fn slot_at(slot: u32) -> usize {
    (FRAMES_HEADER_SIZE + slot * SLOT_SIZE) as usize
}

/// A whole picture of `value`.
fn picture(value: u8) -> Vec<u8> {
    vec![value; PIXEL_BYTES]
}

/// Fills the whole output with one byte.
struct Fill(u8);

impl Cover for Fill {
    fn cover(&mut self, _: &CoverInput<'_>, mut out: FrameMut<'_>) -> Result<(), StageError> {
        out.plane_mut().0.fill(self.0);
        Ok(())
    }
}

/// Sends a frame filled with `value` through `compose`, and the bytes of
/// its proof.
fn send_fill(camera: &mut SectionCamera, value: u8) -> (Result<SendOutcome, StageError>, Vec<u8>) {
    let input = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let time = CaptureTime::from_duration(Duration::ZERO);
    let stamp = input.frame(fixed_generation(1), 0, time).stamp();
    let plan = fake_plan(stamp, PolicyOutput::NoPerson, &[]);
    let mut cover = Fill(value);
    let mut sent = Vec::new();
    let outcome = camera.send_with(|loan| {
        let id = loan.id();
        let frame = input.frame(fixed_generation(1), 0, time);
        let proof = compose(frame, &plan, &PolicyConfig::default(), &mut cover, loan)
            .publish(id)
            .ok()?;
        sent = proof.bytes().to_vec();
        Some(proof)
    });
    (outcome, sent)
}

fn send_neutral(camera: &mut SectionCamera) -> Result<SendOutcome, StageError> {
    camera.send_with(|loan| {
        let id = loan.id();
        OutputFrame::neutral(loan).publish(id).ok()
    })
}

fn frames_object(names: &Names) -> FramesObject {
    FramesObject::create(names, &descriptors()).unwrap()
}

/// `Readers` and `Wake`, the table's header written.
fn table_objects(names: &Names) -> TableObjects {
    let made = TableObjects::create(names, &descriptors()).unwrap();
    readers::init_table(&made.table).unwrap();
    made
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The test's side of a gated hook: the worker reports each turn and the
/// wait it will make next, then waits for `step` before it makes it.
/// Dropping the gate lets the worker run free.
struct Gate {
    turns: Receiver<(Woke, Turn, u32)>,
    go: Sender<()>,
    /// The next wait the last turn reported, in milliseconds.
    wait: Cell<u32>,
}

impl Gate {
    /// The next turn; the worker is held after it.
    fn next(&self) -> (Woke, Turn) {
        let (woke, turn, wait) = self.turns.recv_timeout(BOUND).unwrap();
        self.wait.set(wait);
        (woke, turn)
    }

    /// The wait the worker makes after the turn `next` returned.
    fn wait(&self) -> u32 {
        self.wait.get()
    }

    /// Lets the held worker wait, and returns its next turn.
    fn step(&self) -> (Woke, Turn) {
        self.go.send(()).unwrap();
        self.next()
    }
}

fn gated() -> (Hook, Gate) {
    let (report, turns) = channel();
    let (go, wait) = channel::<()>();
    let (report, wait) = (Mutex::new(report), Mutex::new(wait));
    let hook: Hook = Arc::new(move |woke, turn, next_wait| {
        let _ = lock(&report).send((woke, turn, next_wait));
        let _ = lock(&wait).recv();
    });
    let gate = Gate {
        turns,
        go,
        wait: Cell::new(0),
    };
    (hook, gate)
}

/// A watch on fresh tagged names with a gated hook and its clock fixed at
/// 0. Fields drop in order: the gate first, so the held worker runs free
/// before the watch's drop joins it.
struct Watched {
    gate: Gate,
    watch: Watch,
    names: Names,
}

fn watched() -> Watched {
    watched_on(&tag(), Seams::default())
}

fn watched_on(tag: &str, seams: Seams) -> Watched {
    watched_checked(tag, RegistrationCheck::None, seams)
}

/// As `watched_on`, the watch checking the registration with `check`.
fn watched_checked(tag: &str, check: RegistrationCheck, seams: Seams) -> Watched {
    let (hook, gate) = gated();
    let inner = seams.hook;
    let hook: Hook = Arc::new(move |woke, turn, next_wait| {
        inner(woke, turn, next_wait);
        hook(woke, turn, next_wait);
    });
    let seams = Seams {
        hook,
        now: Some(at(0)),
        ..seams
    };
    Watched {
        gate,
        watch: Watch::build(Names::tagged(tag), check, seams).unwrap(),
        names: Names::tagged(tag),
    }
}

/// Seams with the clock fixed at 0 and the worker's waits cut short, for
/// a watch whose worker the test drives by moving the clock.
fn quick() -> Seams {
    Seams {
        now: Some(at(0)),
        quick_waits: true,
        ..Seams::default()
    }
}

/// A watch on a tag whose `Readers` name a mutex holds, with no gate (it
/// never turns while held): `quick`'s seams, so each try is made as soon
/// as the test's clock makes it due.
fn watch_on_a_held_name() -> (Watch, Handle, Names) {
    let tag = tag();
    let names = Names::tagged(&tag);
    let mutex = create_mutex(names.readers()).unwrap();
    let seams = quick();
    let watch = Watch::build(Names::tagged(&tag), RegistrationCheck::None, seams).unwrap();
    (watch, mutex, names)
}

// Objects.

#[test]
fn the_descriptors_read_back_as_written() {
    print_level();
    let names = Names::tagged(&tag());
    let frames = frames_object(&names);
    let table = table_objects(&names);
    let user = sys::user_sid().unwrap();
    let cases = [
        (&frames.frames, frames_sddl(&user)),
        (&table.readers, readers_sddl(&user)),
        (&table.wake, wake_sddl(&user)),
    ];
    for (handle, sddl) in cases {
        let read = security_of(handle).unwrap();
        let written = normalised(&sddl).unwrap();
        // Owner and DACL as written, the DACL protected.
        let (read_owner_dacl, read_sacl) = read.split_once("S:").unwrap();
        let (written_owner_dacl, _) = written.split_once("S:").unwrap();
        // Both sides printed by the same conversion, so a SID it prints as
        // an alias is printed so on both; the owner is checked by value.
        assert_eq!(
            read_owner_dacl, written_owner_dacl,
            "read {read}, written {written}"
        );
        assert!(read_owner_dacl.contains("D:P("), "read {read}");
        assert_owned_by_the_user(handle);
        // The label as written. The system marks the stored SACL
        // auto-inherited (`AI`, measured on Windows 11), a control flag
        // that grants and refuses nothing, so the ACE alone is compared.
        let label = read_sacl.trim_start_matches(|c: char| c.is_ascii_uppercase());
        assert_eq!(label, "(ML;;NW;;;ME)", "read {read}");
    }
}

/// The owner of the object behind `handle`, compared with the token's user
/// by value; the message prints both in the standard `S-1-…` form.
fn assert_owned_by_the_user(handle: &Handle) {
    let user = sys::user_sid().unwrap();
    let (owner, equal) = owner_of(handle).unwrap();
    assert!(equal, "owner {owner}, user {user}");
    assert_eq!(owner, user);
}

/// What the filter checks before it trusts `Frames` (ADR-0021): opened
/// with `READ_CONTROL` by the user, the owner is the user and the label
/// medium. The user's entries grant `READ_CONTROL` explicitly because the
/// owner-rights entry removes the owner's implicit one.
#[test]
fn a_reader_reads_the_owner_and_the_label() {
    let names = Names::tagged(&tag());
    let _frames = frames_object(&names);
    let _table = table_objects(&names);
    let opened = [
        open_section(names.frames(), READ_CONTROL | FILE_MAP_READ).unwrap(),
        open_section(names.readers(), READ_CONTROL | FILE_MAP_WRITE).unwrap(),
        open_event(names.wake(), READ_CONTROL | EVENT_MODIFY_STATE).unwrap(),
    ];
    for handle in &opened {
        let read = security_of(handle).unwrap();
        assert_owned_by_the_user(handle);
        assert!(read.ends_with("(ML;;NW;;;ME)"), "read {read}");
    }
}

#[test]
fn a_second_create_is_taken_and_leaves_the_first_untouched() {
    let names = Names::tagged(&tag());
    let mut first = frames_object(&names);
    let mut writer = FramesWriter::init(&first.view).unwrap();
    assert!(writer.write(&mut first.view, &picture(7), || 99));
    assert_eq!(
        FramesObject::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
    let reader = FramesReader::open(&names);
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 2);
    assert_eq!((reader.sequence(1), reader.stamp(1)), (2, 99));
    assert_eq!(reader.pixels(1), picture(7));
}

#[test]
fn a_second_table_create_is_taken_and_leaves_the_first_untouched() {
    let names = Names::tagged(&tag());
    let first = table_objects(&names);
    token_word(&first.table, 3).store(7, Ordering::SeqCst);
    assert_eq!(
        TableObjects::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
    let reader = TableReader::open(&names);
    assert_eq!(reader.word(0).load(Ordering::SeqCst), READERS_MAGIC);
    assert_eq!(token_word(&reader.table, 3).load(Ordering::SeqCst), 7);
}

#[test]
fn a_name_held_by_another_object_type_is_taken() {
    let names = Names::tagged(&tag());
    let _frames = create_mutex(names.frames()).unwrap();
    let _readers = create_mutex(names.readers()).unwrap();
    assert_eq!(
        FramesObject::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
    assert_eq!(
        TableObjects::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
}

#[test]
fn a_name_held_with_an_open_descriptor_is_taken() {
    let names = Names::tagged(&tag());
    let open: Vec<u16> = "D:(A;;GA;;;WD)".encode_utf16().chain([0]).collect();
    let Created::New(_held) = sys::create_section(names.frames(), 4096, &open).unwrap() else {
        panic!("the name was free");
    };
    assert!(matches!(
        sys::create_section(names.frames(), 4096, &open),
        Ok(Created::Exists)
    ));
    assert_eq!(
        FramesObject::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
}

#[test]
fn a_taken_wake_name_closes_the_readers_just_made() {
    let names = Names::tagged(&tag());
    let mutex = create_mutex(names.wake()).unwrap();
    assert_eq!(
        TableObjects::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
    assert!(open_section(names.readers(), FILE_MAP_READ).is_err());
    drop(mutex);
    assert!(TableObjects::create(&names, &descriptors()).is_ok());
}

#[test]
fn the_frames_section_cannot_be_opened_for_writing() {
    let names = Names::tagged(&tag());
    let _made = frames_object(&names);
    assert_eq!(
        open_section(names.frames(), FILE_MAP_WRITE).unwrap_err(),
        SysError(ERROR_ACCESS_DENIED)
    );
    let read = open_section(names.frames(), FILE_MAP_READ).unwrap();
    assert!(sys::map_frames(&read).is_err());
}

#[test]
fn the_reader_can_claim_and_set_wake() {
    let names = Names::tagged(&tag());
    let made = table_objects(&names);
    let reader = TableReader::open(&names);
    reader.claim(5, 0xABCD);
    assert_eq!(token_word(&made.table, 5).load(Ordering::SeqCst), 0xABCD);
    reader.set_wake();
    let stop = sys::private_event().unwrap();
    assert_eq!(sys::wait_two(&stop, &made.wake, 0), Waited::Second);
}

#[test]
fn the_frames_section_has_the_layouts_size() {
    let names = Names::tagged(&tag());
    let _made = frames_object(&names);
    let reader = FramesReader::open(&names);
    let region = reader.frames.region_size();
    assert!(region as u64 >= FRAMES_SECTION_SIZE, "{region}");
    assert!((region as u64) < FRAMES_SECTION_SIZE + 4096, "{region}");
}

// Access at other levels, from a thread impersonating a lowered duplicate
// of the process's token.

/// Runs `check` on a new thread at `rid`. Panics when the level cannot be
/// made, unless `GARIM_TEST_LEVELS=optional`; then returns false, which
/// the caller prints as "not shown".
fn at_level(rid: u32, check: impl FnOnce() + Send) -> bool {
    let optional = std::env::var("GARIM_TEST_LEVELS").is_ok_and(|value| value == "optional");
    std::thread::scope(|scope| {
        scope
            .spawn(|| match impersonate_at(rid) {
                Ok(impersonating) => {
                    check();
                    drop(impersonating);
                    true
                }
                Err(_) if optional => false,
                Err(error) => panic!(
                    "integrity level {rid:#x} could not be made ({error:?}); \
                     set GARIM_TEST_LEVELS=optional only where it cannot be"
                ),
            })
            .join()
            .unwrap()
    })
}

fn shown(name: &str, shown: bool) {
    if shown {
        println!("{name}: shown");
    } else {
        println!("{name}: not shown (the level could not be made)");
    }
}

#[test]
fn a_medium_reader_reads_frames_and_cannot_write_them() {
    print_level();
    let names = Names::tagged(&tag());
    let mut made = frames_object(&names);
    let mut writer = FramesWriter::init(&made.view).unwrap();
    assert!(writer.write(&mut made.view, &picture(3), || 1));
    let ran = at_level(MEDIUM_RID, || {
        assert_eq!(sys::integrity_rid().unwrap(), MEDIUM_RID);
        let reader = open_section(names.frames(), FILE_MAP_READ).unwrap();
        let view = map_read(&reader, FRAMES_SECTION_SIZE).unwrap();
        assert_eq!(
            view.load_u32(FRAMES_OFFSET_MAGIC as usize),
            Some(FRAMES_MAGIC)
        );
        assert_eq!(
            open_section(names.frames(), FILE_MAP_WRITE).unwrap_err(),
            SysError(ERROR_ACCESS_DENIED)
        );
        assert!(sys::map_frames(&reader).is_err());
    });
    shown("a_medium_reader_reads_frames_and_cannot_write_them", ran);
}

#[test]
fn a_medium_reader_claims_a_record_and_sets_wake() {
    print_level();
    let names = Names::tagged(&tag());
    let made = table_objects(&names);
    let ran = at_level(MEDIUM_RID, || {
        let reader = TableReader::open(&names);
        reader.claim(0, 42);
        reader.set_wake();
    });
    shown("a_medium_reader_claims_a_record_and_sets_wake", ran);
    if ran {
        assert_eq!(token_word(&made.table, 0).load(Ordering::SeqCst), 42);
        let stop = sys::private_event().unwrap();
        assert_eq!(sys::wait_two(&stop, &made.wake, 0), Waited::Second);
    }
}

#[test]
fn a_low_reader_reads_frames_and_writes_nothing() {
    print_level();
    let names = Names::tagged(&tag());
    let _frames = frames_object(&names);
    let _table = table_objects(&names);
    let ran = at_level(LOW_RID, || {
        assert_eq!(sys::integrity_rid().unwrap(), LOW_RID);
        let reader = open_section(names.frames(), FILE_MAP_READ).unwrap();
        assert!(map_read(&reader, FRAMES_SECTION_SIZE).is_ok());
        assert!(open_section(names.frames(), FILE_MAP_WRITE).is_err());
        assert!(open_section(names.readers(), FILE_MAP_WRITE).is_err());
        assert!(open_event(names.wake(), EVENT_MODIFY_STATE).is_err());
    });
    shown("a_low_reader_reads_frames_and_writes_nothing", ran);
}

#[test]
fn a_low_integrity_process_gets_no_transport() {
    let ran = at_level(LOW_RID, || {
        assert_eq!(SectionCamera::with_tag(size(), &tag()).err(), Some(FATAL));
    });
    shown("a_low_integrity_process_gets_no_transport", ran);
}

/// A thread that impersonates gets no watch, at whatever level, and the
/// process's one watch is not used up by the refusal. What the low thread
/// shows is the impersonation rule; a low-integrity process is `admit`'s
/// pure test only (see the module's note).
#[test]
fn an_impersonating_thread_gets_no_watch() {
    let own = sys::integrity_rid().unwrap();
    for rid in [own, MEDIUM_RID, LOW_RID] {
        let ran = at_level(rid, || {
            assert!(sys::impersonating().unwrap());
            assert!(watch::system_reader_watch().is_none());
        });
        shown(
            &format!("an_impersonating_thread_gets_no_watch at {rid:#x}"),
            ran,
        );
    }
    assert!(!sys::impersonating().unwrap());
    assert!(!PROCESS_WATCH.load(Ordering::SeqCst));
}

#[test]
fn may_feed_is_true_without_impersonation_at_medium_or_above() {
    print_level();
    let rid = sys::process_integrity_rid().unwrap();
    assert!(
        rid >= MEDIUM_RID,
        "the test process must run at medium or above"
    );
    assert!(super::may_feed());
}

#[test]
fn may_feed_is_false_while_impersonating() {
    for rid in [LOW_RID, MEDIUM_RID] {
        let ran = at_level(rid, || assert!(!super::may_feed()));
        shown(
            &format!("may_feed_is_false_while_impersonating at {rid:#x}"),
            ran,
        );
    }
}

/// An anonymous-level token on the thread: `OpenThreadToken` refuses to
/// open it (`ERROR_CANT_OPEN_ANONYMOUS`, 1347), so whether the thread
/// impersonates cannot be read, and `OpenProcessToken`, checked against
/// that token, fails too (`ERROR_BAD_IMPERSONATION_LEVEL`, 1346). The
/// thread only reads under that token and asserts after reverting, since
/// under it a failing assert may be unable to report itself.
#[test]
fn may_feed_is_false_when_the_token_cannot_be_read() {
    std::thread::scope(|scope| {
        scope
            .spawn(|| {
                let (impersonating, process, fed) = {
                    let _anonymous = impersonate_anonymous().unwrap();
                    (
                        sys::impersonating(),
                        sys::process_integrity_rid(),
                        super::may_feed(),
                    )
                };
                println!(
                    "impersonating: {impersonating:?}; process level: {process:?}; \
                     may feed: {fed}"
                );
                assert_eq!(impersonating, Err(SysError(1347)));
                assert_eq!(process, Err(SysError(1346)));
                assert!(!fed);
            })
            .join()
            .unwrap();
    });
}

/// `WRITE_DAC` and `WRITE_OWNER` are refused on all three objects.
fn refuses_descriptor_changes(names: &Names) {
    for access in [WRITE_DAC, WRITE_OWNER] {
        let denied = Err(SysError(ERROR_ACCESS_DENIED));
        let frames = open_section(names.frames(), access).map(drop);
        assert_eq!(frames, denied, "Frames {access:#x}");
        let readers = open_section(names.readers(), access).map(drop);
        assert_eq!(readers, denied, "Readers {access:#x}");
        let wake = open_event(names.wake(), access).map(drop);
        assert_eq!(wake, denied, "Wake {access:#x}");
    }
}

/// At the test process's own level and at medium, each through `at_level`,
/// whose token has no enabled privilege: an enabled
/// `SeTakeOwnershipPrivilege` (as a session whose token holds the
/// take-ownership privilege, such as an elevated SSH session, has) would grant
/// `WRITE_OWNER` whatever the descriptor says.
#[test]
fn the_user_cannot_change_a_descriptor() {
    print_level();
    let names = Names::tagged(&tag());
    let _frames = frames_object(&names);
    let _table = table_objects(&names);
    let own = sys::integrity_rid().unwrap();
    let ran = at_level(own, || refuses_descriptor_changes(&names));
    shown(
        "the_user_cannot_change_a_descriptor at the process's level",
        ran,
    );
    let ran = at_level(MEDIUM_RID, || refuses_descriptor_changes(&names));
    shown("the_user_cannot_change_a_descriptor at medium", ran);
}

/// The product's normal case: a host at medium creates the objects, a
/// reader at medium opens and claims, and a transport and a watch made at
/// medium run.
#[test]
fn a_medium_host_creates_the_objects() {
    print_level();
    let names = Names::tagged(&tag());
    let ran = at_level(MEDIUM_RID, || {
        let frames = frames_object(&names);
        let table = table_objects(&names);
        for handle in [&frames.frames, &table.readers, &table.wake] {
            let read = security_of(handle).unwrap();
            assert_owned_by_the_user(handle);
            assert!(read.contains("D:P("), "read {read}");
            assert!(read.ends_with("(ML;;NW;;;ME)"), "read {read}");
        }
        let reader = TableReader::open(&names);
        reader.claim(1, 9);
        reader.set_wake();
        assert_eq!(token_word(&table.table, 1).load(Ordering::SeqCst), 9);
        let mut camera = camera();
        camera.start().unwrap();
        assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
        let watch = Watch::build(
            Names::tagged(&tag()),
            RegistrationCheck::None,
            Seams::default(),
        )
        .unwrap();
        assert!(wait_until(|| watch.readers() == ReaderCount::Known(0)));
    });
    shown("a_medium_host_creates_the_objects", ran);
}

// The writer, stepped by a reader on the test's thread.

#[test]
fn the_magic_is_stored_last() {
    let names = Names::tagged(&tag());
    let made = frames_object(&names);
    let reader = FramesReader::open(&names);
    let mut before = None;
    let writer = FramesWriter::init_with(&made.view, || {
        before = Some((
            reader.header(FRAMES_OFFSET_MAGIC),
            reader.header(FRAMES_OFFSET_HOST_STATE),
        ));
    });
    assert!(writer.is_some());
    assert_eq!(before, Some((0, HOST_STARTING)));
    let mut header = [0_u8; FRAMES_HEADER_SIZE as usize];
    assert!(reader.frames.copy_out(0, &mut header));
    assert_eq!(check_frames_header(&header, FRAMES_SECTION_SIZE), Ok(()));
}

#[test]
fn a_frame_is_read_back_whole() {
    let names = Names::tagged(&tag());
    let mut made = frames_object(&names);
    let mut writer = FramesWriter::init(&made.view).unwrap();
    let frame: Vec<u8> = (0..PIXEL_BYTES).map(|i| (i % 251) as u8).collect();
    assert!(writer.write(&mut made.view, &frame, || 0x1234_5678_9ABC));
    let reader = FramesReader::open(&names);
    let published = reader.header(FRAMES_OFFSET_PUBLISHED);
    assert_eq!(published, 2);
    assert_eq!(reader.sequence(1), published);
    assert_eq!(reader.stamp(1), 0x1234_5678_9ABC);
    assert!(reader.pixels(1) == frame);
}

#[test]
fn a_reader_between_the_two_sequence_stores_sees_a_mismatch() {
    let names = Names::tagged(&tag());
    let mut made = frames_object(&names);
    let mut writer = FramesWriter::init(&made.view).unwrap();
    let reader = FramesReader::open(&names);
    let mut seen = None;
    let written = writer.write_with(
        &mut made.view,
        &picture(9),
        || 5,
        || {
            seen = Some((
                reader.header(FRAMES_OFFSET_PUBLISHED),
                reader.sequence(1),
                reader.pixels(1) == picture(9),
            ));
        },
    );
    assert!(written);
    // The pixels are in, the slot still reads odd and is not published:
    // a reader's check of the sequence against the published value fails.
    assert_eq!(seen, Some((0, 1, true)));
    assert_eq!(reader.sequence(1), 2);
}

#[test]
fn three_frames_use_slots_one_two_zero() {
    let names = Names::tagged(&tag());
    let mut made = frames_object(&names);
    let mut writer = FramesWriter::init(&made.view).unwrap();
    let reader = FramesReader::open(&names);
    for (value, slot, published) in [(1, 1, 2), (2, 2, 4), (3, 0, 6)] {
        assert!(writer.write(&mut made.view, &picture(value), || 1));
        assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), published);
        assert_eq!(reader.sequence(slot), published);
        assert_eq!(reader.pixels(slot), picture(value));
    }
}

#[test]
fn a_frame_of_the_wrong_length_stores_no_word() {
    let names = Names::tagged(&tag());
    let mut made = frames_object(&names);
    let mut writer = FramesWriter::init(&made.view).unwrap();
    let reader = FramesReader::open(&names);
    for len in [0, PIXEL_BYTES - 1, PIXEL_BYTES + 1] {
        assert!(!writer.write(&mut made.view, &vec![1; len], || 1));
    }
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 0);
    for slot in 0..3 {
        assert_eq!((reader.sequence(slot), reader.stamp(slot)), (0, 0));
    }
    assert!(writer.write(&mut made.view, &picture(1), || 1));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 2);
}

// The transport through the trait.

#[test]
fn make_runs_once_while_stopped_and_nothing_is_sent() {
    let mut camera = camera();
    let mut runs = 0;
    let outcome = camera.send_with(|loan| {
        runs += 1;
        let id = loan.id();
        OutputFrame::neutral(loan).publish(id).ok()
    });
    assert_eq!((outcome, runs), (Ok(SendOutcome::NotFeeding), 1));
    assert!(open_section(camera.names().frames(), FILE_MAP_READ).is_err());
}

#[test]
fn nothing_to_send_writes_nothing() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    assert_eq!(camera.send_with(|_| None), Ok(SendOutcome::NothingToSend));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 0);
    assert_eq!(reader.sequence(1), 0);
    assert_eq!(reader.header(FRAMES_OFFSET_HOST_STATE), HOST_STARTING);
}

#[test]
fn a_foreign_proof_is_fatal_and_the_section_is_unchanged() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    let other: &'static mut FrameBuffer = Box::leak(Box::new(
        FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap(),
    ));
    let outcome = camera.send_with(move |_| {
        let foreign = OutputLoan::new(other.frame_mut());
        let id = foreign.id();
        OutputFrame::neutral(foreign).publish(id).ok()
    });
    assert_eq!(outcome, Err(FATAL));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 0);
    assert_eq!(reader.sequence(1), 0);
}

#[test]
fn with_tag_refuses_an_empty_long_or_backslashed_tag() {
    for bad in [String::new(), "a".repeat(33), String::from("a\\b")] {
        assert_eq!(
            SectionCamera::with_tag(size(), &bad).err(),
            Some(FATAL),
            "{bad}"
        );
    }
    assert!(SectionCamera::with_tag(size(), &"a".repeat(32)).is_ok());
}

/// A create that fails with an error that is not "taken": a backslash in
/// the tag (which `with_tag` refuses) makes the name a path into an object
/// directory that does not exist. A long name would not do: the kernel
/// accepts names well past `MAX_PATH` (measured with 400 characters).
#[test]
fn a_failed_create_is_restart_not_feeding_and_readers_unknown() {
    let names = Names::tagged("no\\such\\directory");
    let mut camera = SectionCamera::with_names(size(), names).unwrap();
    let signals = camera.signals();
    camera.set_now(at(0));
    assert_eq!(camera.start(), Err(RESTART));
    assert_eq!(camera.creates(), 1);
    assert_eq!(signals.session(), SessionState::NotFeeding);
    assert_eq!(signals.readers(), ReaderCount::Unknown);
    camera.set_now(at(10));
    assert_eq!(camera.start(), Err(RESTART));
    assert_eq!(camera.creates(), 1);
}

#[test]
fn start_twice_is_one_start() {
    let mut camera = camera();
    camera.start().unwrap();
    camera.start().unwrap();
    assert_eq!(camera.creates(), 1);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
}

#[test]
fn stop_twice_is_one_stop() {
    let mut camera = camera();
    camera.start().unwrap();
    camera.stop();
    camera.stop();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::NotFeeding));
    camera.start().unwrap();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
}

#[test]
fn dropping_the_transport_stops_it() {
    let tag = tag();
    let mut first = SectionCamera::with_tag(size(), &tag).unwrap();
    first.start().unwrap();
    let reader = FramesReader::open(first.names());
    drop(first);
    assert_eq!(reader.header(FRAMES_OFFSET_HOST_STATE), HOST_STOPPING);
    drop(reader);
    let mut second = SectionCamera::with_tag(size(), &tag).unwrap();
    assert_eq!(second.start(), Ok(()));
}

#[test]
fn after_stop_the_session_is_not_feeding_and_the_readers_unknown() {
    let mut camera = camera();
    camera.start().unwrap();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    camera.stop();
    let signals = camera.signals();
    assert_eq!(signals.readers(), ReaderCount::Unknown);
    assert_eq!(signals.session(), SessionState::NotFeeding);
}

#[test]
fn a_held_name_gives_wait_for_device_and_starts_once_released() {
    let mut camera = camera();
    camera.set_now(at(0));
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    camera.stop();
    let signals = camera.signals();
    for (ms, session) in [
        (0, SessionState::NotFeeding),
        (500, SessionState::NotFeeding),
        (1000, SessionState::NotFeeding),
        (1999, SessionState::NotFeeding),
        (2000, SessionState::NotOwner),
        (2500, SessionState::NotOwner),
    ] {
        camera.set_now(at(ms));
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE), "{ms}");
        assert_eq!(signals.session(), session, "{ms}");
        assert_eq!(signals.readers(), ReaderCount::Unknown, "{ms}");
    }
    // Real tries at 0, 1000 and 2000 only, besides the first start.
    assert_eq!(camera.creates(), 4);
    drop(reader);
    camera.set_now(at(2999));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    camera.set_now(at(3000));
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(signals.session(), SessionState::NotFeeding);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(signals.session(), SessionState::Owner);
}

#[test]
fn a_try_that_is_not_due_touches_nothing() {
    let tag = tag();
    let mut holder = SectionCamera::with_tag(size(), &tag).unwrap();
    holder.start().unwrap();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.set_now(at(0));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.creates(), 1);
    holder.stop();
    camera.set_now(at(999));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.creates(), 1);
}

#[test]
fn a_try_not_due_repeats_the_last_real_result() {
    let tag = tag();
    let mut holder = SectionCamera::with_tag(size(), &tag).unwrap();
    holder.start().unwrap();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.set_now(at(0));
    let first = camera.start();
    camera.set_now(at(10));
    assert_eq!(camera.start(), first);
    assert_eq!(first, Err(WAIT_FOR_DEVICE));
}

/// Once a held name reads `NotOwner`, a real try that fails with a system
/// error reads `NotFeeding`, and a `start` that is not due repeats
/// `Restart` without writing `NotOwner` again.
#[test]
fn a_failed_call_after_not_owner_reads_not_feeding_until_the_next_try() {
    let tag = tag();
    let mut holder = SectionCamera::with_tag(size(), &tag).unwrap();
    holder.start().unwrap();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    let signals = camera.signals();
    for ms in [0, 1000, 2000] {
        camera.set_now(at(ms));
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE), "{ms}");
    }
    assert_eq!(signals.session(), SessionState::NotOwner);
    holder.stop();
    // The name is free now; the next real try fails with a system error.
    camera.fail_open(Some(SysError(8)));
    camera.set_now(at(3000));
    assert_eq!(camera.start(), Err(RESTART));
    assert_eq!(signals.session(), SessionState::NotFeeding);
    assert_eq!(camera.creates(), 4);
    camera.set_now(at(3500));
    assert_eq!(camera.start(), Err(RESTART));
    assert_eq!(signals.session(), SessionState::NotFeeding);
    assert_eq!(camera.creates(), 4);
}

#[test]
fn running_is_written_only_after_the_first_frame_is_published() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    let mut during = None;
    let outcome = camera.send_with(|loan| {
        during = Some(reader.header(FRAMES_OFFSET_HOST_STATE));
        let id = loan.id();
        OutputFrame::neutral(loan).publish(id).ok()
    });
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert_eq!(during, Some(HOST_STARTING));
    assert_eq!(reader.header(FRAMES_OFFSET_HOST_STATE), HOST_RUNNING);
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 2);
}

#[test]
fn a_frame_sent_is_the_proofs_bytes() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    let (outcome, sent) = send_fill(&mut camera, 0x5A);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert!(reader.pixels(1) == sent);
    let stamp = reader.stamp(1);
    assert!(stamp > 0 && stamp <= sys::counter());
}

#[test]
fn a_resend_after_a_sent_frame_sends_the_same_bytes_with_a_new_stamp() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    let (outcome, sent) = send_fill(&mut camera, 0x5A);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert!(sent.iter().all(|&b| b == 0x5A));
    let first = reader.header(FRAMES_OFFSET_PUBLISHED);
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
    let second = reader.header(FRAMES_OFFSET_PUBLISHED);
    assert_eq!(second, first + 2);
    assert_ne!(slot_of(second), slot_of(first));
    assert!(reader.pixels(slot_of(second)) == sent);
    let (old, new) = (reader.stamp(slot_of(first)), reader.stamp(slot_of(second)));
    // A whole plane is copied between the two stamps: they cannot be equal.
    assert!(old < new && new <= sys::counter());
}

#[test]
fn a_resend_sends_the_newest_sent_frame() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    let (first, older) = send_fill(&mut camera, 0x11);
    let (second, newer) = send_fill(&mut camera, 0x22);
    assert_eq!(
        (first, second),
        (Ok(SendOutcome::Sent), Ok(SendOutcome::Sent))
    );
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
    let resent = reader.pixels(slot_of(reader.header(FRAMES_OFFSET_PUBLISHED)));
    assert!(resent == newer);
    assert!(resent != older);
}

#[test]
fn a_frame_stays_resendable_after_a_resend() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    let sent = reader.header(FRAMES_OFFSET_PUBLISHED);
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), sent + 2);
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), sent + 4);
}

/// The closure writes the whole loan through `compose` and then publishes
/// nothing: the staging buffer no longer holds the frame that was sent.
#[test]
fn a_resend_after_a_closure_that_wrote_and_gave_nothing_sends_nothing() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    let published = reader.header(FRAMES_OFFSET_PUBLISHED);
    let input = FrameBuffer::new(PixelFormat::Bgra8, size()).unwrap();
    let time = CaptureTime::from_duration(Duration::ZERO);
    let stamp = input.frame(fixed_generation(1), 0, time).stamp();
    let plan = fake_plan(stamp, PolicyOutput::NoPerson, &[]);
    let outcome = camera.send_with(|loan| {
        let frame = input.frame(fixed_generation(1), 0, time);
        let _drawn = compose(
            frame,
            &plan,
            &PolicyConfig::default(),
            &mut Fill(0x33),
            loan,
        );
        None
    });
    assert_eq!(outcome, Ok(SendOutcome::NothingToSend));
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), published);
}

#[test]
fn a_resend_after_nothing_to_send_sends_nothing() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.send_with(|_| None), Ok(SendOutcome::NothingToSend));
    let published = reader.header(FRAMES_OFFSET_PUBLISHED);
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), published);
}

#[test]
fn a_resend_after_a_not_feeding_send_sends_nothing() {
    let mut camera = camera();
    let (outcome, sent) = send_fill(&mut camera, 0x5A);
    assert_eq!(outcome, Ok(SendOutcome::NotFeeding));
    assert!(!sent.is_empty());
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
}

#[test]
fn a_resend_after_a_failed_send_sends_nothing() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    let published = reader.header(FRAMES_OFFSET_PUBLISHED);
    camera.refuse_writes(true);
    assert_eq!(send_neutral(&mut camera), Err(FATAL));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), published);
    camera.refuse_writes(false);
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), published);
}

#[test]
fn a_failed_resend_leaves_nothing_to_resend() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = FramesReader::open(camera.names());
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    let published = reader.header(FRAMES_OFFSET_PUBLISHED);
    camera.refuse_writes(true);
    assert_eq!(camera.resend(), Err(FATAL));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), published);
    camera.refuse_writes(false);
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), published);
}

#[test]
fn a_stop_then_start_leaves_nothing_to_resend() {
    let mut camera = camera();
    camera.start().unwrap();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    camera.stop();
    assert_eq!(camera.start(), Ok(()));
    let reader = FramesReader::open(camera.names());
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 0);
    assert_eq!(reader.header(FRAMES_OFFSET_HOST_STATE), HOST_STARTING);
}

#[test]
fn a_start_while_feeding_keeps_the_frame_resendable() {
    let mut camera = camera();
    camera.start().unwrap();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(camera.resend(), Ok(SendOutcome::Sent));
}

#[test]
fn a_frame_composed_with_no_session_is_not_resent_after_a_start() {
    let mut camera = camera();
    let (outcome, _) = send_fill(&mut camera, 0x5A);
    assert_eq!(outcome, Ok(SendOutcome::NotFeeding));
    assert_eq!(camera.start(), Ok(()));
    let reader = FramesReader::open(camera.names());
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 0);
    assert_eq!(reader.header(FRAMES_OFFSET_HOST_STATE), HOST_STARTING);
}

#[test]
fn a_refused_or_untried_start_after_a_stop_leaves_nothing_to_resend() {
    let mut camera = camera();
    camera.set_now(at(0));
    camera.start().unwrap();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    camera.stop();
    let _held = frames_object(camera.names());
    let creates = camera.creates();
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.creates(), creates + 1);
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
    camera.set_now(at(500));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(camera.creates(), creates + 1);
    assert_eq!(camera.resend(), Ok(SendOutcome::NothingToSend));
}

#[test]
fn a_second_transport_with_another_tag_runs_beside_the_first() {
    let mut first = camera();
    let mut second = camera();
    first.start().unwrap();
    second.start().unwrap();
    assert_eq!(send_neutral(&mut first), Ok(SendOutcome::Sent));
    assert_eq!(send_neutral(&mut second), Ok(SendOutcome::Sent));
}

/// The transport's signals carry its session and never a count: the
/// readers read `Unknown` through start, send, stop and a held name.
#[test]
fn the_transports_signals_follow_its_session_and_never_count() {
    let tag = tag();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    let signals = camera.signals();
    let both = || (signals.session(), signals.readers());
    let unknown = ReaderCount::Unknown;
    assert_eq!(both(), (SessionState::NotStarted, unknown));
    camera.set_now(at(0));
    camera.start().unwrap();
    assert_eq!(both(), (SessionState::NotFeeding, unknown));
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(both(), (SessionState::Owner, unknown));
    camera.stop();
    assert_eq!(both(), (SessionState::NotFeeding, unknown));
    let mut holder = SectionCamera::with_tag(size(), &tag).unwrap();
    holder.start().unwrap();
    camera.set_now(at(5000));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    camera.set_now(at(7000));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(both(), (SessionState::NotOwner, unknown));
    assert!(
        signals
            .take_written()
            .iter()
            .all(|written| matches!(written, Written::Session(_)))
    );
}

#[test]
fn the_transport_creates_frames_only() {
    let mut camera = camera();
    camera.start().unwrap();
    let names = camera.names();
    assert!(open_section(names.frames(), FILE_MAP_READ).is_ok());
    assert!(open_section(names.readers(), FILE_MAP_READ).is_err());
    assert!(open_event(names.wake(), EVENT_MODIFY_STATE).is_err());
}

// The registration check on the transport's start, with the answer
// scripted: the registry itself is read by the tests after these.

/// A camera whose check answers `answer` on every real try.
fn checked(answer: Registered) -> SectionCamera {
    let mut camera = camera();
    camera.script_registration(Some(answer));
    camera.set_now(at(0));
    camera
}

#[test]
fn an_unregistered_filter_gives_wait_for_device_and_driver_absent_and_creates_nothing() {
    let mut camera = checked(Registered::No);
    let signals = camera.signals();
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(signals.session(), SessionState::DriverAbsent);
    assert_eq!((camera.checks(), camera.creates()), (1, 0));
    assert!(open_section(camera.names().frames(), FILE_MAP_READ).is_err());
    // The try wrote the absent driver only, never `NotFeeding` before it.
    assert_eq!(
        signals.take_written(),
        [Written::Session(SessionState::DriverAbsent)]
    );
}

#[test]
fn driver_absent_holds_on_every_pass_between_tries() {
    let mut camera = checked(Registered::No);
    let signals = camera.signals();
    for ms in [0, 1, 500, 999, 1000, 1500, 2000, 2999, 5000] {
        camera.set_now(at(ms));
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE), "{ms}");
        assert_eq!(signals.session(), SessionState::DriverAbsent, "{ms}");
    }
    assert!(
        signals
            .take_written()
            .iter()
            .all(|written| *written == Written::Session(SessionState::DriverAbsent))
    );
    assert_eq!(camera.creates(), 0);
}

/// A run of refusals that ends in a try finding the filter gone does not
/// come back as `NotOwner` once the filter is there again and the names
/// are still held.
#[test]
fn an_absent_filter_ends_a_run_of_refusals_and_never_reads_not_owner() {
    let tag = tag();
    let mut holder = SectionCamera::with_tag(size(), &tag).unwrap();
    holder.start().unwrap();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.script_registration(Some(Registered::Yes));
    let signals = camera.signals();
    for ms in [0, 1000] {
        camera.set_now(at(ms));
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE), "{ms}");
        assert_eq!(signals.session(), SessionState::NotFeeding, "{ms}");
    }
    camera.script_registration(Some(Registered::No));
    for ms in [2000, 2500] {
        camera.set_now(at(ms));
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE), "{ms}");
        assert_eq!(signals.session(), SessionState::DriverAbsent, "{ms}");
    }
    camera.script_registration(Some(Registered::Yes));
    for ms in [3000, 3500, 4000, 4999] {
        camera.set_now(at(ms));
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE), "{ms}");
        assert_eq!(signals.session(), SessionState::NotFeeding, "{ms}");
    }
    camera.set_now(at(5000));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(signals.session(), SessionState::NotOwner);
}

/// As above, for a try whose read of the registration failed: a run of
/// refusals before it is over, so the names held again after it read
/// `NotFeeding` for two seconds anew.
#[test]
fn a_failed_read_ends_a_run_of_refusals_and_never_reads_not_owner() {
    let tag = tag();
    let mut holder = SectionCamera::with_tag(size(), &tag).unwrap();
    holder.start().unwrap();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.script_registration(Some(Registered::Yes));
    let signals = camera.signals();
    for ms in [0, 1000] {
        camera.set_now(at(ms));
        assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE), "{ms}");
    }
    camera.script_registration(Some(Registered::Undecided(5)));
    for ms in [2000, 3000, 4000, 5000] {
        camera.set_now(at(ms));
        assert_eq!(camera.start(), Err(RESTART), "{ms}");
        assert_eq!(signals.session(), SessionState::NotFeeding, "{ms}");
    }
    camera.script_registration(Some(Registered::Yes));
    camera.set_now(at(6000));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(signals.session(), SessionState::NotFeeding);
}

#[test]
fn an_undecided_check_is_restart_and_not_feeding() {
    let mut camera = checked(Registered::Undecided(5));
    let signals = camera.signals();
    for ms in [0, 500, 1000, 1500] {
        camera.set_now(at(ms));
        assert_eq!(camera.start(), Err(RESTART), "{ms}");
        assert_eq!(signals.session(), SessionState::NotFeeding, "{ms}");
    }
    assert_eq!((camera.checks(), camera.creates()), (2, 0));
}

#[test]
fn the_check_runs_at_most_once_a_second() {
    let tag = tag();
    let mut holder = SectionCamera::with_tag(size(), &tag).unwrap();
    holder.start().unwrap();
    for answer in [Registered::Yes, Registered::No, Registered::Undecided(5)] {
        let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
        camera.script_registration(Some(answer));
        for ms in (0..=3000).step_by(10) {
            camera.set_now(at(ms));
            assert!(camera.start().is_err(), "{answer:?} {ms}");
        }
        // Real tries at 0, 1000, 2000 and 3000 only.
        assert_eq!(camera.checks(), 4, "{answer:?}");
    }
}

#[test]
fn registration_appearing_lets_the_next_try_start() {
    let mut camera = checked(Registered::No);
    let signals = camera.signals();
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    camera.script_registration(Some(Registered::Yes));
    camera.set_now(at(999));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(signals.session(), SessionState::DriverAbsent);
    camera.set_now(at(1000));
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(signals.session(), SessionState::NotFeeding);
    assert_eq!((camera.checks(), camera.creates()), (2, 1));
}

#[test]
fn the_first_frame_sent_reads_owner() {
    let mut camera = checked(Registered::Yes);
    let signals = camera.signals();
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(signals.session(), SessionState::NotFeeding);
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(signals.session(), SessionState::Owner);
    // Feeding: no further check.
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(camera.checks(), 1);
}

#[test]
fn stop_clears_the_remembered_reason() {
    let mut camera = checked(Registered::No);
    let signals = camera.signals();
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    camera.stop();
    assert_eq!(signals.session(), SessionState::NotFeeding);
    camera.script_registration(Some(Registered::Yes));
    camera.set_now(at(10));
    assert_eq!(camera.start(), Ok(()));
    assert_eq!((camera.checks(), camera.creates()), (2, 1));
}

#[test]
fn a_tagged_camera_does_not_check() {
    let mut camera = camera();
    let signals = camera.signals();
    assert_eq!(camera.start(), Ok(()));
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(signals.session(), SessionState::Owner);
    assert_eq!(camera.checks(), 0);
}

// The registry read, under the user's classes (no elevation). Microsoft,
// "Registry Keys Affected by WOW64": `HKEY_CURRENT_USER\SOFTWARE\Classes\CLSID`
// is "Redirected" (Windows 7 and newer), as
// `HKEY_LOCAL_MACHINE\SOFTWARE\Classes\CLSID` is, and "Redirected keys in
// these registry paths are effectively redirected for HKEY_CLASSES_ROOT
// also"; so a key written in one view here is not seen in the other, and
// a read that ignored its view flag fails these tests. Each test has its
// own pair of test GUIDs for the category and the class, never the real
// video input category, and removes them before and after.

/// A string default value as the registry stores it: UTF-16 with its NUL.
fn string_value(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// What `RegistryKeys` would be for a test pair, with the keys of both
/// views removed now and when dropped.
struct TestRegistration {
    category: &'static str,
    class: &'static str,
}

impl TestRegistration {
    fn new(category: &'static str, class: &'static str) -> TestRegistration {
        let made = TestRegistration { category, class };
        made.remove();
        made
    }

    /// Opens up both keys' DACLs first, in both views: a run killed while
    /// an `Unreadable` held them would otherwise leave keys that this
    /// delete is refused, on every later run. The owner keeps `WRITE_DAC`
    /// under the deny rule, so this works on a locked key.
    fn remove(&self) {
        for view in [View::Native64, View::Wow32] {
            for path in [self.instance(), self.server()] {
                match registry::set_class_key_dacl(view, &path, OPEN_DACL) {
                    Ok(()) | Err(SysError(ERROR_FILE_NOT_FOUND)) => {}
                    Err(error) => panic!("{view:?}: {error:?}"),
                }
            }
            for key in [self.category, self.class] {
                registry::delete_class_tree(view, key).unwrap();
            }
        }
    }

    fn instance(&self) -> String {
        format!("{}\\Instance\\{}", self.category, self.class)
    }

    fn server(&self) -> String {
        format!("{}\\InprocServer32", self.class)
    }

    /// Both keys in `view`, the server's default a path.
    fn register(&self, view: View) {
        registry::create_class_key(view, &self.instance(), None).unwrap();
        let path = string_value("C:\\Garim\\garim-camera-test.dll");
        registry::create_class_key(view, &self.server(), Some((REG_SZ, &path))).unwrap();
    }

    fn keys(&self) -> RegistrationKeys {
        RegistrationKeys::new(RegistryRoot::UserClasses, self.category, self.class)
    }

    fn read(&self) -> (ViewAnswer, ViewAnswer) {
        let keys = self.keys();
        (
            sys::camera_registration(View::Native64, &keys),
            sys::camera_registration(View::Wow32, &keys),
        )
    }
}

impl Drop for TestRegistration {
    fn drop(&mut self) {
        self.remove();
    }
}

const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const REG_DWORD: u32 = 4;

#[test]
fn both_keys_in_a_view_read_present() {
    let test = TestRegistration::new(
        "{FADEF900-09BD-4D95-87CA-690524397179}",
        "{B150121F-4C83-410D-B01A-0606C6E7B19B}",
    );
    test.register(View::Native64);
    test.register(View::Wow32);
    assert_eq!(test.read(), (ViewAnswer::Present, ViewAnswer::Present));
}

#[test]
fn each_view_reads_its_own() {
    let native = TestRegistration::new(
        "{172FD441-446C-47E1-A382-F5F87481B158}",
        "{354EFA19-B597-4215-A9F3-F03283B21DEA}",
    );
    let wow = TestRegistration::new(
        "{54EFEDE5-C52E-4502-AFC5-02BD8F3C0A96}",
        "{208BAD50-1447-4D3A-97DB-6B9B716D2ECA}",
    );
    native.register(View::Native64);
    wow.register(View::Wow32);
    assert_eq!(native.read(), (ViewAnswer::Present, ViewAnswer::Absent));
    assert_eq!(wow.read(), (ViewAnswer::Absent, ViewAnswer::Present));
}

#[test]
fn a_missing_instance_key_reads_absent() {
    let test = TestRegistration::new(
        "{BA206CAE-8CCF-4815-8AE4-1F9179D00E5F}",
        "{EF08F453-40B0-42B7-BCD1-F4225FA75746}",
    );
    let path = string_value("C:\\Garim\\garim-camera-test.dll");
    registry::create_class_key(View::Native64, &test.server(), Some((REG_SZ, &path))).unwrap();
    assert_eq!(test.read(), (ViewAnswer::Absent, ViewAnswer::Absent));
}

#[test]
fn a_missing_server_key_reads_absent() {
    let test = TestRegistration::new(
        "{7FAE0C3F-4958-433B-BA47-7299FCA0BCA8}",
        "{AF1BDC28-DEE7-45CD-ACE4-B051639008A8}",
    );
    registry::create_class_key(View::Native64, &test.instance(), None).unwrap();
    assert_eq!(test.read(), (ViewAnswer::Absent, ViewAnswer::Absent));
}

/// The predicate only: nothing here deletes.
#[test]
fn a_class_tree_is_deleted_only_by_a_class_id() {
    for name in [
        "",
        "\\",
        "{1234}",
        "D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24",
        "{G75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}",
        "0D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}",
        "{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E240",
        "{g75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}",
    ] {
        assert!(!registry::deletable_name(name), "{name:?}");
    }
    assert!(registry::deletable_name(
        "{172FD441-446C-47E1-A382-F5F87481B158}"
    ));
}

/// The guard's wiring: the name is no class id, and `CLSID\{name}` does not
/// exist, so even an unguarded delete would remove nothing.
#[test]
#[should_panic(expected = "only class ids")]
fn a_class_tree_that_is_not_a_class_id_is_not_deleted() {
    let _ = registry::delete_class_tree(View::Native64, "{garim-not-a-class-id}");
}

/// The instance in one view and the server in the other: no consumer can
/// use that, since the listing and COM each resolve within one view.
#[test]
fn keys_split_across_views_read_absent() {
    let test = TestRegistration::new(
        "{6B04090A-572F-4C21-8322-F835057B15AA}",
        "{98FB9E16-7EC4-4AAC-93F2-8E12C01697E9}",
    );
    let path = string_value("C:\\Garim\\garim-camera-test.dll");
    registry::create_class_key(View::Native64, &test.instance(), None).unwrap();
    registry::create_class_key(View::Wow32, &test.server(), Some((REG_SZ, &path))).unwrap();
    assert_eq!(test.read(), (ViewAnswer::Absent, ViewAnswer::Absent));
}

/// A server key without its default value, with a `REG_DWORD` default, or
/// with an empty string: COM could not load any of them.
#[test]
fn a_server_without_a_string_default_reads_absent() {
    let test = TestRegistration::new(
        "{F89AC3E4-659F-42D5-9364-C7F6381CADAA}",
        "{086F88D2-D354-49C3-B5EB-D0C5CA33C70A}",
    );
    registry::create_class_key(View::Native64, &test.instance(), None).unwrap();
    registry::create_class_key(View::Native64, &test.server(), None).unwrap();
    assert_eq!(test.read(), (ViewAnswer::Absent, ViewAnswer::Absent));
    let dword = 1_u32.to_le_bytes();
    registry::create_class_key(View::Native64, &test.server(), Some((REG_DWORD, &dword))).unwrap();
    assert_eq!(test.read(), (ViewAnswer::Absent, ViewAnswer::Absent));
}

#[test]
fn an_empty_path_is_absent() {
    let test = TestRegistration::new(
        "{DED3CAE8-F95E-47EC-AEEC-7DBB42424847}",
        "{CCEE1DA6-F1A5-40EB-88A9-D67847E657A4}",
    );
    registry::create_class_key(View::Wow32, &test.instance(), None).unwrap();
    let empty = string_value("");
    registry::create_class_key(View::Wow32, &test.server(), Some((REG_SZ, &empty))).unwrap();
    assert_eq!(test.read(), (ViewAnswer::Absent, ViewAnswer::Absent));
}

#[test]
fn an_expandable_string_reads_present() {
    let test = TestRegistration::new(
        "{BEA053FB-BDA8-45AE-A642-32DAB55F081B}",
        "{C6759B53-3973-4829-8456-95DD40FE56F1}",
    );
    registry::create_class_key(View::Wow32, &test.instance(), None).unwrap();
    let path = string_value("%ProgramFiles%\\Garim\\garim-camera-test.dll");
    registry::create_class_key(View::Wow32, &test.server(), Some((REG_EXPAND_SZ, &path))).unwrap();
    assert_eq!(test.read(), (ViewAnswer::Absent, ViewAnswer::Present));
}

/// The DACL a test key is given back before it is removed.
const OPEN_DACL: &str = "D:P(A;;KA;;;OW)(A;;KA;;;WD)";
/// Win32 `ERROR_FILE_NOT_FOUND`: the key is not there.
const ERROR_FILE_NOT_FOUND: u32 = 2;

/// A key whose DACL denies reading to everyone, the owner keeping the
/// right to change the DACL and to delete; the DACL is opened up again
/// when dropped, so the test's keys can be removed.
struct Unreadable {
    view: View,
    path: String,
}

impl Unreadable {
    fn new(view: View, path: String) -> Unreadable {
        registry::set_class_key_dacl(view, &path, "D:P(D;;KR;;;WD)(A;;KA;;;OW)").unwrap();
        Unreadable { view, path }
    }
}

impl Drop for Unreadable {
    fn drop(&mut self) {
        registry::set_class_key_dacl(self.view, &self.path, OPEN_DACL).unwrap();
    }
}

/// A registry call that fails otherwise than "not found" is never read as
/// absent: here the instance key cannot be read in the 64-bit view, and
/// the server key cannot be read in the 32-bit view.
#[test]
fn a_key_the_user_cannot_read_reads_failed() {
    let test = TestRegistration::new(
        "{DCD73513-5959-4414-B44B-9DDE155E1221}",
        "{6AC68177-1116-44A5-99EA-7A9AEFFF9C73}",
    );
    test.register(View::Native64);
    test.register(View::Wow32);
    let instance = Unreadable::new(View::Native64, test.instance());
    let server = Unreadable::new(View::Wow32, test.server());
    assert_eq!(
        test.read(),
        (
            ViewAnswer::Failed(ERROR_ACCESS_DENIED),
            ViewAnswer::Failed(ERROR_ACCESS_DENIED)
        )
    );
    drop((instance, server));
    drop(test);
    for view in [View::Native64, View::Wow32] {
        for key in [
            "{DCD73513-5959-4414-B44B-9DDE155E1221}",
            "{6AC68177-1116-44A5-99EA-7A9AEFFF9C73}",
        ] {
            assert!(
                !registry::class_key_exists(view, key).unwrap(),
                "{view:?} {key}"
            );
        }
    }
}

/// A camera under the product's names on a machine where Garim Camera is
/// not registered (CI's test jobs; the test machines when no filter test
/// runs): `WaitForDevice`, `DriverAbsent`, nothing created. Where the
/// product's class key is there in either view, the precondition does
/// not hold and the test says "not shown" and passes.
#[test]
fn the_product_camera_without_the_filter_registered_creates_nothing() {
    let class = super::layout::CAMERA_CLSID;
    let registered = [View::Native64, View::Wow32]
        .into_iter()
        .any(|view| registry::classes_root_key_exists(view, class).unwrap());
    if registered {
        println!(
            "the product camera without the filter registered: \
             not shown (Garim Camera is registered on this machine)"
        );
        return;
    }
    let mut camera = SectionCamera::new(size()).unwrap();
    let signals = camera.signals();
    camera.set_now(at(0));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(signals.session(), SessionState::DriverAbsent);
    assert_eq!((camera.checks(), camera.creates()), (1, 0));
    assert!(open_section(camera.names().frames(), FILE_MAP_READ).is_err());
}

#[test]
fn the_product_keys_name_the_product_clsid_under_the_video_input_category() {
    let keys = product_registration();
    let text = |wide: &[u16]| String::from_utf16(wide.strip_suffix(&[0]).unwrap()).unwrap();
    assert_eq!(
        text(keys.instance()),
        "CLSID\\{860BB310-5D01-11D0-BD3B-00A0C911CE86}\\Instance\\{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}"
    );
    assert_eq!(
        text(keys.server()),
        "CLSID\\{D75DA6C3-A8AB-4E26-A7D9-52FCAD776E24}\\InprocServer32"
    );
}

/// `Watch::system` builds over exactly these parts, so a product watch
/// that does not check the transport's registration cannot pass here
/// (`system` itself cannot run in a test: one watch per process).
#[test]
fn the_product_watch_checks_the_products_registration() {
    let (names, keys) = watch::product_watch_parts();
    assert_eq!(names, Names::product());
    assert_eq!(keys, product_registration());
}

// The readers table on the host's side.

#[test]
fn a_claimed_record_is_counted_and_freed_after_the_timeout() {
    let names = Names::tagged(&tag());
    let made = table_objects(&names);
    let reader = TableReader::open(&names);
    reader.claim(3, 77);
    let mut memory = ReaderMemory::default();
    let mut count = |ms| readers::scan(&made.table, &mut memory, at(ms)).unwrap();
    assert_eq!((count(0).count, count(999).count), (1, 1));
    let freed = count(1000);
    assert_eq!((freed.count, freed.freed, freed.any_claimed), (0, 1, false));
    assert_eq!(token_word(&made.table, 3).load(Ordering::SeqCst), 0);
}

#[test]
fn a_record_claimed_anew_is_not_freed() {
    let names = Names::tagged(&tag());
    let made = table_objects(&names);
    token_word(&made.table, 2).store(8, Ordering::SeqCst);
    assert!(!readers::free(&made.table, 2, 7));
    assert_eq!(token_word(&made.table, 2).load(Ordering::SeqCst), 8);
    assert!(readers::free(&made.table, 2, 8));
    assert_eq!(token_word(&made.table, 2).load(Ordering::SeqCst), 0);
}

#[test]
fn rewriting_the_header_leaves_the_beat() {
    let names = Names::tagged(&tag());
    let made = table_objects(&names);
    let reader = TableReader::open(&names);
    reader
        .word(READERS_OFFSET_HOST_BEAT)
        .store(41, Ordering::SeqCst);
    reader.word(0).store(0, Ordering::SeqCst);
    readers::init_table(&made.table).unwrap();
    assert_eq!(reader.word(0).load(Ordering::SeqCst), READERS_MAGIC);
    assert_eq!(reader.beat(), 41);
}

#[test]
fn stop_wins_over_a_set_wake() {
    let stop = sys::private_event().unwrap();
    let wake = sys::private_event().unwrap();
    sys::set(&wake).unwrap();
    sys::set(&stop).unwrap();
    assert_eq!(sys::wait_two(&stop, &wake, 0), Waited::First);
}

// The reader watch.

#[test]
fn the_process_flag_admits_one_watch() {
    let flag = AtomicBool::new(false);
    assert!(watch::take_the_one(&flag));
    assert!(!watch::take_the_one(&flag));
    assert!(!watch::take_the_one(&flag));
}

#[test]
fn the_watch_creates_readers_and_wake_and_no_frames() {
    let watched = watched();
    let names = &watched.names;
    assert!(open_section(names.readers(), FILE_MAP_WRITE).is_ok());
    assert!(open_event(names.wake(), EVENT_MODIFY_STATE).is_ok());
    assert!(open_section(names.frames(), FILE_MAP_READ).is_err());
}

#[test]
fn readers_and_wake_carry_the_descriptors() {
    let watched = watched();
    let names = &watched.names;
    let user = sys::user_sid().unwrap();
    let opened = [
        (
            open_section(names.readers(), READ_CONTROL | FILE_MAP_WRITE).unwrap(),
            readers_sddl(&user),
        ),
        (
            open_event(names.wake(), READ_CONTROL | EVENT_MODIFY_STATE).unwrap(),
            wake_sddl(&user),
        ),
    ];
    for (handle, sddl) in &opened {
        let read = security_of(handle).unwrap();
        let written = normalised(sddl).unwrap();
        let (read_owner_dacl, _) = read.split_once("S:").unwrap();
        let (written_owner_dacl, _) = written.split_once("S:").unwrap();
        assert_eq!(read_owner_dacl, written_owner_dacl, "read {read}");
        assert_owned_by_the_user(handle);
        assert!(read.ends_with("(ML;;NW;;;ME)"), "read {read}");
    }
}

/// The worker is told to stop before it starts: one that scans before its
/// first wait scans exactly once; one that waited first would see the stop
/// and never scan.
#[test]
fn the_first_scan_runs_at_once() {
    let (report, turns) = channel();
    let report = Mutex::new(report);
    let seams = Seams {
        hook: Arc::new(move |woke, turn, _| {
            let _ = lock(&report).send((woke, turn));
        }),
        now: Some(at(0)),
        stopped: true,
        quick_waits: false,
    };
    let watch = Watch::build(Names::tagged(&tag()), RegistrationCheck::None, seams).unwrap();
    let (woke, turn) = turns.recv_timeout(BOUND).unwrap();
    assert_eq!((woke, turn.scan), (Woke::Start, true));
    assert_eq!(watch.readers(), ReaderCount::Known(0));
    drop(watch);
    assert!(turns.try_recv().is_err());
}

/// The mandatory "nothing" case: no reader ever claims, and the count is a
/// known zero after the first scan, never `Unknown`.
#[test]
fn a_watch_with_no_reader_counts_zero_after_its_first_scan() {
    let watched = watched();
    assert_eq!(watched.gate.next(), (Woke::Start, start_turn()));
    assert_eq!(watched.watch.readers(), ReaderCount::Known(0));
    assert!(!watched.watch.held());
}

fn start_turn() -> Turn {
    Turn {
        beat: true,
        scan: true,
    }
}

#[test]
fn the_watchs_count_follows_the_table() {
    let watched = watched();
    let (gate, watch) = (&watched.gate, &watched.watch);
    gate.next();
    assert_eq!(watch.readers(), ReaderCount::Known(0));
    let reader = TableReader::open(&watched.names);
    reader.claim(6, 0x77);
    reader.set_wake();
    assert_eq!(gate.step(), (Woke::Wake, start_turn()));
    assert_eq!(watch.readers(), ReaderCount::Known(1));
    // The reader never counts its heartbeat up: a second later it is freed.
    watch.set_now(at(1000));
    reader.set_wake();
    assert_eq!(gate.step().0, Woke::Wake);
    assert_eq!(watch.readers(), ReaderCount::Known(0));
    assert_eq!(watch.frees(), 1);
    assert_eq!(token_word(&reader.table, 6).load(Ordering::SeqCst), 0);
}

#[test]
fn a_claimed_record_makes_the_next_wait_a_beat_period() {
    let watched = watched();
    watched.gate.next();
    assert_eq!(watched.gate.wait(), WAKE_TIMEOUT_MS);
    let reader = TableReader::open(&watched.names);
    reader.claim(4, 0x55);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.gate.wait(), HOST_BEAT_PERIOD_MS);
}

#[test]
fn the_last_record_freed_returns_the_wait_to_a_second() {
    let watched = watched();
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(4, 0x55);
    reader.set_wake();
    watched.gate.step();
    assert_eq!(watched.gate.wait(), HOST_BEAT_PERIOD_MS);
    // The reader never counts its heartbeat up: a second later it is freed.
    watched.watch.set_now(at(1000));
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(token_word(&reader.table, 4).load(Ordering::SeqCst), 0);
    assert_eq!(watched.gate.wait(), WAKE_TIMEOUT_MS);
}

#[test]
fn a_medium_reader_claims_and_is_counted_with_no_transport_started() {
    print_level();
    let watched = watched();
    watched.gate.next();
    let ran = at_level(MEDIUM_RID, || {
        let reader = TableReader::open(&watched.names);
        reader.claim(0, 42);
        reader.set_wake();
    });
    shown(
        "a_medium_reader_claims_and_is_counted_with_no_transport_started",
        ran,
    );
    if ran {
        assert_eq!(watched.gate.step().0, Woke::Wake);
        assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
        assert!(open_section(watched.names.frames(), FILE_MAP_READ).is_err());
    }
}

#[test]
fn the_beat_word_changes_between_two_looks_of_a_reader() {
    let watched = watched();
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    let first = reader.beat();
    reader.set_wake();
    watched.gate.step();
    assert_ne!(reader.beat(), first);
}

#[test]
fn a_claim_and_wake_bring_a_beat_at_once() {
    let watched = watched();
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    let before = reader.beat();
    reader.claim(2, 5);
    reader.set_wake();
    let (woke, turn) = watched.gate.step();
    assert_eq!((woke, turn.beat), (Woke::Wake, true));
    assert_eq!(reader.beat(), before.wrapping_add(1));
}

/// A claim whose `Wake` was consumed by someone else (or never set) is
/// found by the scan that ends the next wait, a timeout of a second (cut
/// short by `quick`'s seams; the turn is still the timeout's).
#[test]
fn a_claim_whose_wake_is_lost_is_found_by_the_idle_scan() {
    let watched = watched_on(&tag(), quick());
    watched.gate.next();
    TableReader::open(&watched.names).claim(9, 3);
    watched.watch.set_now(at(1000));
    let (woke, turn) = watched.gate.step();
    assert_eq!((woke, turn.scan), (Woke::Timeout, true));
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
}

/// The scan that found no record left the next wait a second long; a
/// claim and `Wake` made before that wait began (while the worker was
/// held after the scan) end it at once.
#[test]
fn a_claim_during_the_scan_that_goes_idle_wakes_the_next_wait() {
    let watched = watched();
    let (_, turn) = watched.gate.next();
    assert!(turn.scan);
    let reader = TableReader::open(&watched.names);
    reader.claim(1, 11);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
}

#[test]
fn the_count_is_unknown_before_the_first_scan() {
    let (watch, mutex, names) = watch_on_a_held_name();
    assert_eq!(watch.readers(), ReaderCount::Unknown);
    assert!(!watch.held());
    drop(mutex);
    watch.set_now(at(1000));
    assert!(wait_until(|| watch.readers() == ReaderCount::Known(0)));
    assert!(open_section(names.readers(), FILE_MAP_WRITE).is_ok());
}

/// The bound the crate publishes is the one the watch judges by: a scan
/// exactly that old still gives the count, a microsecond later (the watch
/// keeps its times in microseconds) `Unknown`. It fails if
/// `reader_count_stale_after` answers a duration that differs by a
/// microsecond or more or if the comparison were `>=`. The rig's clock
/// stands still through a scan, so this does not show how a look is dated.
/// The watch's bound is two scan intervals of a second.
#[test]
fn the_published_bound_is_the_one_the_watch_judges_by() {
    let bound = crate::reader_count_stale_after().unwrap();
    assert_eq!(bound, Duration::from_secs(2));
    let watched = watched();
    watched.gate.next();
    let watch = &watched.watch;
    watch.set_now(at(0) + bound);
    assert_eq!(watch.readers(), ReaderCount::Known(0));
    watch.set_now(at(0) + bound + Duration::from_micros(1));
    assert_eq!(watch.readers(), ReaderCount::Unknown);
}

/// The mandatory "errors" case for a step: the hook panics on the first
/// turn; the count reads `Unknown`, the worker beats once more, backs off
/// and scans again on its next turn.
#[test]
fn a_panicking_step_reads_unknown_and_the_worker_goes_on() {
    let calls = AtomicUsize::new(0);
    let seams = Seams {
        hook: Arc::new(move |_, _, _| {
            if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                panic!("a step failed");
            }
        }),
        ..quick()
    };
    let watched = watched_on(&tag(), seams);
    let (woke, turn) = watched.gate.next();
    assert_eq!((woke, turn.scan), (Woke::Timeout, true));
    let written = watched.watch.signals().take_written();
    let expected = [
        Written::Readers(ReaderCount::Known(0)),
        Written::Readers(ReaderCount::Unknown),
        Written::Readers(ReaderCount::Known(0)),
    ];
    assert_eq!(written, expected);
    // Start's beat, the recovery's, and this turn's.
    assert_eq!(TableReader::open(&watched.names).beat(), 3);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(0));
}

/// Every wait fails, the back-off's too: the worker sleeps its back-off
/// (cut to a millisecond) and still ends on drop, by the stopping flag.
#[test]
fn a_worker_whose_waits_fail_still_stops() {
    let Watched { gate, watch, names } = watched_on(&tag(), quick());
    gate.next();
    watch.fail_waits(true);
    drop(gate);
    let (done, ended) = channel();
    std::thread::spawn(move || {
        drop(watch);
        let _ = done.send(());
    });
    ended.recv_timeout(BOUND).unwrap();
    assert!(open_section(names.readers(), FILE_MAP_READ).is_err());
}

/// Holds `Readers`; the clock is moved before each of the worker's tries
/// and the test waits for the try to be made.
fn held_watch() -> (Watch, Handle, Names) {
    let (watch, mutex, names) = watch_on_a_held_name();
    assert_eq!(watch.creates(), 1);
    watch.set_now(at(1500));
    assert!(wait_until(|| watch.creates() >= 2));
    assert!(!watch.held());
    watch.set_now(at(2500));
    assert!(wait_until(|| watch.creates() >= 3));
    (watch, mutex, names)
}

#[test]
fn a_held_readers_name_reads_unknown_and_is_reported_held_after_two_seconds() {
    let (watch, mutex, _names) = watch_on_a_held_name();
    assert!(!watch.held());
    assert_eq!(watch.readers(), ReaderCount::Unknown);
    watch.set_now(at(1500));
    assert!(wait_until(|| watch.creates() >= 2));
    assert!(!watch.held(), "held after 1.5 s of refusals");
    // The next try is due a second after the last.
    watch.set_now(at(2500));
    assert!(wait_until(|| watch.creates() >= 3));
    assert!(watch.held());
    assert_eq!(watch.readers(), ReaderCount::Unknown);
    drop(mutex);
}

/// While held there are no objects and so no scan: this holds with or
/// without the `held` check in `readers`, which stays as the rule's
/// statement in code. No state has both a held name and a scan to show it.
#[test]
fn while_held_the_count_is_unknown() {
    let (watch, _mutex, _names) = held_watch();
    assert!(watch.held());
    assert_eq!(watch.readers(), ReaderCount::Unknown);
}

#[test]
fn a_held_name_is_retried_and_taken_when_it_frees() {
    let (watch, mutex, names) = held_watch();
    assert!(watch.held());
    drop(mutex);
    watch.set_now(at(3500));
    assert!(wait_until(|| watch.readers() == ReaderCount::Known(0)));
    assert!(!watch.held());
    assert!(open_event(names.wake(), EVENT_MODIFY_STATE).is_ok());
}

/// A create that fails for another reason than a held name (a name into
/// an object directory that does not exist): `Unknown`, never held, tried
/// again.
#[test]
fn a_create_that_fails_otherwise_reads_unknown_and_not_held() {
    let watch = Watch::build(
        Names::tagged("no\\such\\directory"),
        RegistrationCheck::None,
        quick(),
    )
    .unwrap();
    assert_eq!(watch.readers(), ReaderCount::Unknown);
    watch.set_now(at(5000));
    assert!(wait_until(|| watch.creates() >= 2));
    assert!(!watch.held());
    assert_eq!(watch.readers(), ReaderCount::Unknown);
}

#[test]
fn a_damaged_header_reads_unknown_once_and_is_rewritten() {
    let watched = watched();
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.word(0).store(0, Ordering::SeqCst);
    let beat = reader.beat();
    reader.set_wake();
    assert_eq!(watched.gate.step(), (Woke::Wake, start_turn()));
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert_eq!(reader.word(0).load(Ordering::SeqCst), READERS_MAGIC);
    assert_eq!(reader.beat(), beat.wrapping_add(1));
    reader.set_wake();
    watched.gate.step();
    assert_eq!(watched.watch.readers(), ReaderCount::Known(0));
}

#[test]
fn the_watchs_count_is_not_touched_by_a_transport_start_or_stop() {
    let tag = tag();
    let watched = watched_on(&tag, Seams::default());
    watched.gate.next();
    let signals = watched.watch.signals();
    signals.take_written();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.start().unwrap();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    camera.stop();
    drop(camera);
    assert_eq!(signals.take_written(), []);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(0));
}

#[test]
fn stop_of_the_transport_leaves_readers_and_wake() {
    let tag = tag();
    let watched = watched_on(&tag, Seams::default());
    watched.gate.next();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.start().unwrap();
    camera.stop();
    let reader = TableReader::open(&watched.names);
    assert_eq!(reader.word(0).load(Ordering::SeqCst), READERS_MAGIC);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(0));
}

/// Dropping the watch joins its worker, waiting on its stop event and
/// `Wake`, and closes both objects: the names are free again.
#[test]
fn dropping_the_watch_closes_readers_and_wake() {
    let Watched { gate, watch, names } = watched();
    gate.next();
    drop(gate);
    drop(watch);
    assert!(open_section(names.readers(), FILE_MAP_READ).is_err());
    assert!(open_event(names.wake(), EVENT_MODIFY_STATE).is_err());
    assert!(TableObjects::create(&names, &descriptors()).is_ok());
}

/// `Frames` held by another program: the transport is refused, and a
/// record a consumer claims in this host's table is not counted as a
/// reader of this host (ADR-0012).
#[test]
fn a_transport_and_a_watch_with_frames_held_by_another_program() {
    let tag = tag();
    let names = Names::tagged(&tag);
    let _mutex = create_mutex(names.frames()).unwrap();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    let watched = watched_on(&tag, Seams::default());
    watched.gate.next();
    assert_eq!(watched.watch.readers(), ReaderCount::Known(0));
    let reader = TableReader::open(&watched.names);
    reader.claim(3, 11);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert!(!watched.watch.held());
}

// The watch and the filter's registration (ADR-0012: a record of a filter
// that is not registered, or whose registration cannot be read, gives
// `Unknown`, not a count).

/// A scripted registration answer the test can change, and the number of
/// times the watch asked for it. It only counts: a panic inside the worker
/// would be caught and read as `Unknown`, which could hide a wrong order.
#[derive(Clone)]
struct Script {
    answer: Arc<Mutex<Registered>>,
    calls: Arc<AtomicUsize>,
}

impl Script {
    fn new(answer: Registered) -> Script {
        Script {
            answer: Arc::new(Mutex::new(answer)),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    /// The answer every later read gives.
    fn set(&self, answer: Registered) {
        *lock(&self.answer) = answer;
    }

    fn check(&self) -> RegistrationCheck {
        let script = self.clone();
        RegistrationCheck::Scripted(Arc::new(move || {
            script.calls.fetch_add(1, Ordering::SeqCst);
            *lock(&script.answer)
        }))
    }
}

// Counting the WARN events of one thread.

/// Counts the WARN events logged on a thread that asked to be counted.
/// One subscriber serves the whole test process, installed as the global
/// default on first use, as `linux/tests.rs` (`log_count`),
/// `garim-capture/src/macos/tests/log_count.rs` and
/// `garim-app/src/test_log.rs` do: a per-thread subscriber lets another
/// thread cache a callsite as never enabled (tokio-rs/tracing issues 3611
/// and 2874). A `#[cfg(test)]` helper of another module or crate cannot
/// be imported here, so this follows the same approach. Those helpers
/// count the calling thread; the watch warns on its worker thread, so the
/// worker counts itself, from inside the watch's hook (which runs on the
/// worker after each turn), and hands its count out.
mod warn_count {
    use std::cell::Cell;
    use std::sync::OnceLock;

    use tracing::level_filters::LevelFilter;
    use tracing::{Event, Level, Metadata, Subscriber, span};

    thread_local! {
        static COUNTING: Cell<bool> = const { Cell::new(false) };
        static WARNINGS: Cell<usize> = const { Cell::new(0) };
    }

    static INSTALLED: OnceLock<bool> = OnceLock::new();

    /// Starts counting on the calling thread from zero; it counts until
    /// the thread ends.
    pub(super) fn count_this_thread() {
        let installed = *INSTALLED
            .get_or_init(|| tracing::subscriber::set_global_default(CountOnThread).is_ok());
        assert!(
            installed,
            "another global tracing subscriber was installed first"
        );
        tracing::callsite::rebuild_interest_cache();
        WARNINGS.with(|warnings| warnings.set(0));
        COUNTING.with(|counting| counting.set(true));
    }

    /// The WARN events logged on the calling thread since it started
    /// counting.
    pub(super) fn warnings_of_this_thread() -> usize {
        WARNINGS.with(Cell::get)
    }

    /// Interested in WARN and above on every thread (an answer that
    /// depended on the thread would be cached for all of them); counts on
    /// counting threads.
    struct CountOnThread;

    impl Subscriber for CountOnThread {
        fn enabled(&self, metadata: &Metadata<'_>) -> bool {
            *metadata.level() <= Level::WARN
        }
        fn max_level_hint(&self) -> Option<LevelFilter> {
            Some(LevelFilter::WARN)
        }
        fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
            span::Id::from_u64(1)
        }
        fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
        fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
        fn event(&self, event: &Event<'_>) {
            if *event.metadata().level() != Level::WARN
                || !COUNTING.try_with(Cell::get).unwrap_or(false)
            {
                return;
            }
            let _ = WARNINGS.try_with(|count| count.set(count.get() + 1));
        }
        fn enter(&self, _: &span::Id) {}
        fn exit(&self, _: &span::Id) {}
    }
}

fn counts_above_zero(written: &[Written]) -> bool {
    written
        .iter()
        .any(|write| matches!(write, Written::Readers(ReaderCount::Known(n)) if *n > 0))
}

/// A reader claims and beats while the filter's keys are in neither view:
/// the count is `Unknown` at every scan, never `Known(1)`.
#[test]
fn a_record_of_an_unregistered_filter_reads_unknown() {
    let test = TestRegistration::new(
        "{4EC2377D-698D-47DF-908A-97A6A43E6BE5}",
        "{24AA4F76-74BA-4EEB-B615-67474C1D4A3E}",
    );
    let watched = watched_checked(
        &tag(),
        RegistrationCheck::Keys(test.keys()),
        Seams::default(),
    );
    watched.gate.next();
    let signals = watched.watch.signals();
    signals.take_written();
    let reader = TableReader::open(&watched.names);
    reader.claim(2, 9);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    for ms in [1000, 2000] {
        reader.beat_record(2);
        watched.watch.set_now(at(ms));
        reader.set_wake();
        assert_eq!(watched.gate.step().0, Woke::Wake);
        assert_eq!(watched.watch.readers(), ReaderCount::Unknown, "{ms}");
    }
    assert!(!counts_above_zero(&signals.take_written()));
}

#[test]
fn a_registered_filters_record_is_counted() {
    let test = TestRegistration::new(
        "{67198883-4F51-40CA-B03A-D202F888B53B}",
        "{B6BCA0FA-2A86-4E2B-B37F-29A7911B5656}",
    );
    test.register(View::Native64);
    let watched = watched_checked(
        &tag(),
        RegistrationCheck::Keys(test.keys()),
        Seams::default(),
    );
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(5, 3);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
}

/// The 64-bit view's instance key cannot be read and the 32-bit view has
/// nothing: undecided, so `Unknown`.
#[test]
fn a_registration_that_cannot_be_read_reads_unknown() {
    let test = TestRegistration::new(
        "{B460E671-EFAB-46B5-AA8D-B3F35C06E959}",
        "{581BCDA6-6D2B-457E-8D6B-036798F3F1BA}",
    );
    test.register(View::Native64);
    let _unreadable = Unreadable::new(View::Native64, test.instance());
    let watched = watched_checked(
        &tag(),
        RegistrationCheck::Keys(test.keys()),
        Seams::default(),
    );
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(1, 4);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
}

/// Registered after a scan found it absent: the first scan once the
/// remembered answer is a scan interval old counts the record.
#[test]
fn the_registration_returning_lets_the_next_scan_count() {
    let test = TestRegistration::new(
        "{00CCC510-6F69-459F-AC0E-1B626AB63E80}",
        "{5CC247B4-FF3A-48DF-AB78-312E8E51FE9B}",
    );
    let watched = watched_checked(
        &tag(),
        RegistrationCheck::Keys(test.keys()),
        Seams::default(),
    );
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(7, 8);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    test.register(View::Wow32);
    reader.beat_record(7);
    watched.watch.set_now(at(900));
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
}

#[test]
fn a_scan_with_no_record_does_not_read_the_registry() {
    let script = Script::new(Registered::No);
    let watched = watched_checked(&tag(), script.check(), Seams::default());
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    for ms in [0, 1000, 2000] {
        watched.watch.set_now(at(ms));
        reader.set_wake();
        assert_eq!(watched.gate.step().0, Woke::Wake);
        assert_eq!(watched.watch.readers(), ReaderCount::Known(0), "{ms}");
    }
    assert_eq!(script.calls(), 0);
}

/// Every value the scan stores, in order: the turn that found the record
/// stores only `Unknown`, so no `Known(1)` stood before the answer came.
#[test]
fn the_count_is_never_published_before_its_registration_result() {
    let script = Script::new(Registered::No);
    let watched = watched_checked(&tag(), script.check(), Seams::default());
    watched.gate.next();
    assert_eq!(script.calls(), 0);
    let signals = watched.watch.signals();
    signals.take_written();
    let reader = TableReader::open(&watched.names);
    reader.claim(3, 21);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    let written = signals.take_written();
    assert!(!counts_above_zero(&written), "{written:?}");
    assert_eq!(written, [Written::Readers(ReaderCount::Unknown)]);
    assert_eq!(script.calls(), 1);
}

/// A watch made without a check (the tagged test watches) counts a record
/// whatever the registry says.
#[test]
fn a_watch_that_does_not_check_counts_as_before() {
    let watched = watched();
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(0, 12);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
}

/// While a transport of the watch's names feeds, the watch does not ask
/// (ADR-0021: a feeding host notices an unregistered filter at its next
/// start); once it stops, the next scan asks and reads `Unknown`.
#[test]
fn a_feeding_transport_of_the_same_names_keeps_the_count_as_it_was() {
    let tag = tag();
    let script = Script::new(Registered::No);
    let watched = watched_checked(&tag, script.check(), Seams::default());
    watched.gate.next();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.start().unwrap();
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.signals().session(), SessionState::Owner);
    let reader = TableReader::open(&watched.names);
    reader.claim(4, 6);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
    assert_eq!(script.calls(), 0);
    camera.stop();
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert_eq!(script.calls(), 1);
}

/// A transport of the watch's names whose own start found `answer` (and
/// so reads `session`) is not feeding: the watch asks, and a record of a
/// filter that is not registered, or whose registration cannot be read,
/// reads `Unknown`.
fn a_transport_whose_check_failed_leaves_the_watch_asking(
    answer: Registered,
    session: SessionState,
) {
    let tag = tag();
    let script = Script::new(answer);
    let watched = watched_checked(&tag, script.check(), Seams::default());
    watched.gate.next();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.script_registration(Some(answer));
    camera.set_now(at(0));
    assert!(camera.start().is_err());
    assert_eq!(camera.signals().session(), session);
    let reader = TableReader::open(&watched.names);
    reader.claim(2, 14);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert_eq!(script.calls(), 1);
}

#[test]
fn a_transport_that_found_the_filter_unregistered_does_not_set_the_mark() {
    a_transport_whose_check_failed_leaves_the_watch_asking(
        Registered::No,
        SessionState::DriverAbsent,
    );
}

#[test]
fn a_transport_that_could_not_read_the_registration_does_not_set_the_mark() {
    a_transport_whose_check_failed_leaves_the_watch_asking(
        Registered::Undecided(5),
        SessionState::NotFeeding,
    );
}

/// `Frames` held by another object: the transport's start is refused and
/// it does not feed, so the watch asks (here: registered, and the count is
/// still withheld, because the `Frames` name is someone else's).
#[test]
fn a_transport_that_does_not_own_frames_does_not_set_the_mark() {
    let tag = tag();
    let names = Names::tagged(&tag);
    let _mutex = create_mutex(names.frames()).unwrap();
    let script = Script::new(Registered::Yes);
    let watched = watched_checked(&tag, script.check(), Seams::default());
    watched.gate.next();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    let reader = TableReader::open(&watched.names);
    reader.claim(8, 2);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert_eq!(script.calls(), 1);
    assert_eq!(watched.watch.looks(), 1);
}

#[test]
fn a_transport_under_other_names_does_not_set_the_mark() {
    let script = Script::new(Registered::No);
    let watched = watched_checked(&tag(), script.check(), Seams::default());
    watched.gate.next();
    let mut other = camera();
    other.start().unwrap();
    assert_eq!(send_neutral(&mut other), Ok(SendOutcome::Sent));
    let reader = TableReader::open(&watched.names);
    reader.claim(4, 6);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert_eq!(script.calls(), 1);
}

/// Two cannot both feed under one `Frames` name, so the mark itself: it
/// counts its holders.
#[test]
fn two_transports_of_the_same_names_keep_the_mark_until_both_drop() {
    let names = Names::tagged(&tag());
    assert!(!transport_started(&names));
    let first = TransportMark::new(&names);
    let second = TransportMark::new(&names);
    assert!(transport_started(&names));
    drop(first);
    assert!(transport_started(&names));
    drop(second);
    assert!(!transport_started(&names));
}

/// Any process of the user can set `Wake`, and each `Wake` scans: the
/// registry is read once for a run of them, and again only once the
/// answer is a scan interval old (900 ms: a record still for 1000 ms
/// would be freed and nothing read).
#[test]
fn a_storm_of_wake_reads_the_registry_at_most_once_a_scan_interval() {
    let script = Script::new(Registered::Yes);
    let watched = watched_checked(&tag(), script.check(), Seams::default());
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(9, 1);
    for _ in 0..20 {
        reader.set_wake();
        assert_eq!(watched.gate.step().0, Woke::Wake);
        assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
    }
    assert_eq!(script.calls(), 1);
    watched.watch.set_now(at(900));
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
    assert_eq!(script.calls(), 2);
}

/// A registry that cannot be read is not read again on every `Wake`: one
/// read for a run of them inside the interval, and every count `Unknown`.
#[test]
fn a_storm_of_wake_reads_a_failing_registry_once_a_scan_interval() {
    let script = Script::new(Registered::Undecided(5));
    let watched = watched_checked(&tag(), script.check(), Seams::default());
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(9, 1);
    for _ in 0..20 {
        reader.set_wake();
        assert_eq!(watched.gate.step().0, Woke::Wake);
        assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    }
    assert_eq!(script.calls(), 1);
}

/// The answer of each read, a scan interval apart: a warning when it turns
/// to not registered or unreadable, none when it repeats, none for
/// registered. Counted on the watch's worker thread, which starts counting
/// in the hook after its first turn (a scan with no record, which warns
/// nothing) and hands out its count after every turn.
#[test]
fn the_watch_warns_once_per_change_of_the_registration_answer() {
    let warnings = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&warnings);
    let started = AtomicBool::new(false);
    let seams = Seams {
        hook: Arc::new(move |_, _, _| {
            if !started.swap(true, Ordering::SeqCst) {
                warn_count::count_this_thread();
            }
            seen.store(warn_count::warnings_of_this_thread(), Ordering::SeqCst);
        }),
        ..Seams::default()
    };
    let script = Script::new(Registered::No);
    let watched = watched_checked(&tag(), script.check(), seams);
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(6, 30);
    let answers = [
        Registered::No,
        Registered::No,
        Registered::Undecided(5),
        Registered::Undecided(5),
        Registered::Yes,
        Registered::No,
    ];
    for (read, answer) in (0_u64..).zip(answers) {
        script.set(answer);
        reader.beat_record(6);
        watched.watch.set_now(at(900 * read));
        reader.set_wake();
        assert_eq!(watched.gate.step().0, Woke::Wake);
    }
    assert_eq!(script.calls(), 6);
    assert_eq!(warnings.load(Ordering::SeqCst), 3);
}

// The watch and the `Frames` name (ADR-0012, ADR-0021: a record claimed
// while another holder has `Frames` is not a reader of this host).

/// A watch on `tag` that does not check the registration, after one scan
/// that found one claimed record: what it reads, and the looks at
/// `Frames` it made.
fn one_claimed_scan(tag: &str) -> (ReaderCount, u64) {
    let watched = watched_on(tag, Seams::default());
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(3, 17);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    (watched.watch.readers(), watched.watch.looks())
}

#[test]
fn a_record_while_no_frames_exist_is_counted() {
    assert_eq!(one_claimed_scan(&tag()), (ReaderCount::Known(1), 1));
}

/// Another kind of object under the name (code 6 to the look).
#[test]
fn a_record_while_frames_is_another_kind_of_object_reads_unknown() {
    let tag = tag();
    let _mutex = create_mutex(Names::tagged(&tag).frames()).unwrap();
    assert_eq!(one_claimed_scan(&tag), (ReaderCount::Unknown, 1));
}

#[test]
fn a_record_while_a_frames_section_opens_reads_unknown() {
    let tag = tag();
    let open: Vec<u16> = "D:(A;;GA;;;WD)".encode_utf16().chain([0]).collect();
    let names = Names::tagged(&tag);
    let Created::New(_held) = sys::create_section(names.frames(), 4096, &open).unwrap() else {
        panic!("the name was free");
    };
    assert!(open_section(names.frames(), SECTION_QUERY).is_ok());
    assert_eq!(one_claimed_scan(&tag), (ReaderCount::Unknown, 1));
}

/// An empty DACL refuses everyone the open for query: a creator that
/// refuses the user cannot make the name read as absent.
#[test]
fn a_record_while_a_frames_section_refuses_the_user_reads_unknown() {
    let tag = tag();
    let refusing: Vec<u16> = "D:".encode_utf16().chain([0]).collect();
    let names = Names::tagged(&tag);
    let Created::New(_held) = sys::create_section(names.frames(), 4096, &refusing).unwrap() else {
        panic!("the name was free");
    };
    assert_eq!(
        open_section(names.frames(), SECTION_QUERY).unwrap_err(),
        SysError(ERROR_ACCESS_DENIED)
    );
    assert_eq!(one_claimed_scan(&tag), (ReaderCount::Unknown, 1));
}

#[test]
fn a_scan_with_no_record_does_not_look_at_frames() {
    let watched = watched();
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    for ms in [0, 1000, 2000] {
        watched.watch.set_now(at(ms));
        reader.set_wake();
        assert_eq!(watched.gate.step().0, Woke::Wake);
        assert_eq!(watched.watch.readers(), ReaderCount::Known(0), "{ms}");
    }
    assert_eq!(watched.watch.looks(), 0);
}

/// A started transport's `Frames` is its own: not looked at, counted.
#[test]
fn a_started_transport_is_not_looked_at() {
    let tag = tag();
    let watched = watched_on(&tag, Seams::default());
    watched.gate.next();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.start().unwrap();
    let reader = TableReader::open(&watched.names);
    reader.claim(4, 6);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
    assert_eq!(watched.watch.looks(), 0);
}

/// After this host's own stop a consumer can still hold the old section:
/// the name is present and the count withheld until it lets go.
#[test]
fn a_consumer_holding_a_stopped_transports_frames_withholds_the_count() {
    let tag = tag();
    let watched = watched_on(&tag, Seams::default());
    watched.gate.next();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.start().unwrap();
    let consumer = FramesReader::open(&watched.names);
    camera.stop();
    let reader = TableReader::open(&watched.names);
    reader.claim(5, 9);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    drop(consumer);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
}

/// Both must allow: registered with `Frames` present, and absent while
/// not registered, each withholds; registered and absent counts.
#[test]
fn the_registration_and_the_frames_name_must_both_allow_the_count() {
    let tag = tag();
    let mutex = create_mutex(Names::tagged(&tag).frames()).unwrap();
    let script = Script::new(Registered::Yes);
    let watched = watched_checked(&tag, script.check(), Seams::default());
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(2, 5);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    drop(mutex);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
    script.set(Registered::No);
    reader.beat_record(2);
    watched.watch.set_now(at(900));
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert_eq!(script.calls(), 2);
    assert_eq!(watched.watch.looks(), 3);
}

/// Seams whose hook counts the WARN events of the watch's worker from the
/// end of its first turn on (a scan with no record, which warns nothing),
/// and the count, handed out after every turn (as in
/// `the_watch_warns_once_per_change_of_the_registration_answer`).
fn counting_warnings() -> (Seams, Arc<AtomicUsize>) {
    let warnings = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&warnings);
    let started = AtomicBool::new(false);
    let seams = Seams {
        hook: Arc::new(move |_, _, _| {
            if !started.swap(true, Ordering::SeqCst) {
                warn_count::count_this_thread();
            }
            seen.store(warn_count::warnings_of_this_thread(), Ordering::SeqCst);
        }),
        ..Seams::default()
    };
    (seams, warnings)
}

/// Every scan of a storm of `Wake` looks once, and the warning is logged
/// once per change to present (counted on the worker as in
/// `the_watch_warns_once_per_change_of_the_registration_answer`).
#[test]
fn a_storm_of_wake_looks_once_per_scan_and_warns_once_per_change() {
    let (seams, warnings) = counting_warnings();
    let tag = tag();
    let names = Names::tagged(&tag);
    let mutex = create_mutex(names.frames()).unwrap();
    let watched = watched_on(&tag, seams);
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(6, 30);
    for _ in 0..20 {
        reader.set_wake();
        assert_eq!(watched.gate.step().0, Woke::Wake);
        assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    }
    assert_eq!(watched.watch.looks(), 20);
    assert_eq!(warnings.load(Ordering::SeqCst), 1);
    drop(mutex);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
    let _again = create_mutex(names.frames()).unwrap();
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert_eq!(watched.watch.looks(), 22);
    assert_eq!(warnings.load(Ordering::SeqCst), 2);
}

/// A watch scripted not registered, a record claimed and one scan that
/// withheld it (the worker held after it by the gate), then a tagged
/// transport of the same names started (tagged transports do not check).
fn withheld_then_started() -> (Watched, SectionCamera) {
    let tag = tag();
    let script = Script::new(Registered::No);
    let watched = watched_checked(&tag, script.check(), Seams::default());
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(1, 23);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.start().unwrap();
    (watched, camera)
}

/// Read while the worker is still held: a later scan would publish
/// `Known` anyway. Under a run that shares one process between tests,
/// another test's transport or watch could hold the marks' lock at the
/// instant of the read and make it read `Unknown`; nextest runs each test
/// in its own process.
#[test]
fn a_count_withheld_before_the_transport_started_reads_known_once_it_has() {
    let (watched, _camera) = withheld_then_started();
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
}

/// The wait after the withholding scan fails: the step's recovery clears
/// the withheld count, and the next turn is a timeout's with no scan (the
/// fixed clock has not moved).
#[test]
fn a_withheld_count_reads_unknown_after_a_failed_step() {
    let (watched, _camera) = withheld_then_started();
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
    watched.watch.fail_waits(true);
    watched.gate.step();
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
}

/// The marks' lock held on another thread (a `std::sync::Mutex` must not
/// be locked twice on one thread): `readers()` does not wait for it and
/// reads `Unknown`. Under a run that shares one process between tests,
/// another test's transport or watch could also make the try busy at the
/// final read; nextest runs each test in its own process.
#[test]
fn a_withheld_count_reads_unknown_while_the_marks_lock_is_busy() {
    let (watched, _camera) = withheld_then_started();
    let (taken, held) = channel::<()>();
    let (release, released) = channel::<()>();
    let holder = std::thread::spawn(move || {
        let _marks = hold_marks();
        taken.send(()).unwrap();
        released.recv_timeout(BOUND).unwrap();
    });
    held.recv_timeout(BOUND).unwrap();
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    release.send(()).unwrap();
    holder.join().unwrap();
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
}

/// The marks' lock poisoned by a thread that panicked while holding it:
/// `readers()` uses it as it is. The lock stays poisoned for the rest of
/// the process, which every use of it allows; this relies on one process
/// per test (nextest) only so that no other test meets a poisoned lock,
/// as the busy-lock test relies on it for its reads.
#[test]
fn a_poisoned_marks_lock_is_used_as_it_is() {
    let poisoner = std::thread::spawn(|| {
        let _marks = hold_marks();
        panic!("poisoning the marks' lock");
    });
    assert!(poisoner.join().is_err());
    let (watched, _camera) = withheld_then_started();
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
}

/// The registration is read between the scan's check that no transport is
/// started and its look at `Frames`: the scripted answer starts a tagged
/// transport of the watch's names right there, so the look meets this
/// host's own new `Frames`. No warning, and the count reads `Known` once
/// the transport is started. A transport is not `Send`, so it is kept on
/// the worker thread that started it, in a thread-local that drops it when
/// the worker ends (after the scan, at the watch's drop).
#[test]
fn a_look_that_met_our_own_starting_transport_does_not_warn() {
    thread_local! {
        static STARTED: std::cell::RefCell<Option<SectionCamera>> =
            const { std::cell::RefCell::new(None) };
    }
    let (seams, warnings) = counting_warnings();
    let tag = tag();
    let started = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&started);
    let camera_tag = tag.clone();
    let check = RegistrationCheck::Scripted(Arc::new(move || {
        let mut camera = SectionCamera::with_tag(size(), &camera_tag).unwrap();
        camera.start().unwrap();
        STARTED.with(|cell| *cell.borrow_mut() = Some(camera));
        seen.store(true, Ordering::SeqCst);
        Registered::Yes
    }));
    let watched = watched_checked(&tag, check, seams);
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(2, 19);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert!(started.load(Ordering::SeqCst));
    assert_eq!(watched.watch.looks(), 1);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
    assert_eq!(warnings.load(Ordering::SeqCst), 0);
}

/// A holder warned about, then this host's transport started and stopped
/// (scans while it was started do not look): a holder present after the
/// stop is warned about again.
#[test]
fn a_holder_after_our_transport_stopped_is_warned_about_again() {
    let (seams, warnings) = counting_warnings();
    let tag = tag();
    let names = Names::tagged(&tag);
    let holder = create_mutex(names.frames()).unwrap();
    let watched = watched_on(&tag, seams);
    watched.gate.next();
    let reader = TableReader::open(&watched.names);
    reader.claim(4, 27);
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert_eq!(warnings.load(Ordering::SeqCst), 1);
    drop(holder);
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.start().unwrap();
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Known(1));
    camera.stop();
    let _holder = create_mutex(names.frames()).unwrap();
    reader.set_wake();
    assert_eq!(watched.gate.step().0, Woke::Wake);
    assert_eq!(watched.watch.readers(), ReaderCount::Unknown);
    assert_eq!(watched.watch.looks(), 2);
    assert_eq!(warnings.load(Ordering::SeqCst), 2);
}
