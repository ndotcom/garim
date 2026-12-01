// SPDX-License-Identifier: GPL-3.0-or-later
//! The Windows transport against the real system: the objects and their
//! access, the frame writer stepped by a reader in the test, the trait's
//! outcomes, and the worker. Every test uses names with a tag unique to
//! the process and the test, so tests run in parallel and beside a host.
//! No test sleeps: waits on the worker go through a channel or a bounded
//! loop of yields.
//!
//! The access tests run checks on a thread that impersonates the process's
//! token at a lowered integrity level, and fail when that cannot be set up.
//! Set `GARIM_TEST_LEVELS=optional` only where a level cannot be made (a
//! process already below the level asked for); they then print "not shown"
//! instead. On the Windows test machines and on CI it stays unset.

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::mpsc::sync_channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use garim_core::test_support::{fake_plan, fixed_generation};
use garim_core::{
    CaptureTime, Cover, CoverInput, FrameBuffer, FrameMut, FrameSize, OutputFrame, OutputLoan,
    PixelFormat, PolicyConfig, PolicyOutput, Recovery, Stage, StageError, compose,
};

use super::camera::SectionCamera;
use super::layout::{
    FRAMES_HEADER_SIZE, FRAMES_MAGIC, FRAMES_OFFSET_HOST_STATE, FRAMES_OFFSET_MAGIC,
    FRAMES_OFFSET_PUBLISHED, FRAMES_SECTION_SIZE, HOST_RUNNING, HOST_STARTING, HOST_STOPPING,
    READERS_HEADER_SIZE, RECORD_SIZE, ReaderMemory, SLOT_HEADER_SIZE, SLOT_OFFSET_SEQUENCE,
    SLOT_OFFSET_STAMP, SLOT_SIZE, check_frames_header,
};
use super::objects::{
    CreateError, Descriptors, Names, Objects, frames_sddl, readers_sddl, wake_sddl,
};
use super::readers::{self, Hook, Worker};
use super::sys::testing::{
    ReadView, create_mutex, impersonate_at, map_read, normalised, open_event, open_section,
    owner_of, security_of,
};
use super::sys::{self, Created, Handle, MEDIUM_RID, PIXEL_BYTES, SysError, TableView, Waited};
use super::writer::FramesWriter;
use crate::VirtualCamera;
use crate::camera::{ReaderCount, SendOutcome, SessionState, Signals};

const LOW_RID: u32 = 0x1000;
const FILE_MAP_READ: u32 = 4;
const FILE_MAP_WRITE: u32 = 2;
const EVENT_MODIFY_STATE: u32 = 2;
const READ_CONTROL: u32 = 0x0002_0000;
const WRITE_DAC: u32 = 0x0004_0000;
const WRITE_OWNER: u32 = 0x0008_0000;
const ERROR_ACCESS_DENIED: u32 = 5;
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

/// A reader opening the objects by name as the filter will: `Frames`
/// read-only, `Readers` for writing, `Wake` to set.
struct TestReader {
    _frames: Handle,
    frames: ReadView,
    _readers: Handle,
    table: TableView,
    wake: Handle,
}

impl TestReader {
    fn open(names: &Names) -> TestReader {
        let frames = open_section(names.frames(), FILE_MAP_READ).unwrap();
        let readers = open_section(names.readers(), FILE_MAP_WRITE).unwrap();
        TestReader {
            frames: map_read(&frames, FRAMES_SECTION_SIZE).unwrap(),
            _frames: frames,
            table: sys::map_table(&readers).unwrap(),
            _readers: readers,
            wake: open_event(names.wake(), EVENT_MODIFY_STATE).unwrap(),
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

    /// Claims record `record` with `token`, as a streaming filter does.
    fn claim(&self, record: u32, token: u32) {
        token_word(&self.table, record)
            .compare_exchange(0, token, Ordering::SeqCst, Ordering::SeqCst)
            .unwrap();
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

fn objects(names: &Names) -> Objects {
    Objects::create(names, &descriptors()).unwrap()
}

/// A hook that reports each scan on a channel.
fn scan_channel() -> (Hook, std::sync::mpsc::Receiver<()>) {
    let (sender, scans) = sync_channel(64);
    let sender = Mutex::new(sender);
    let hook: Hook = Arc::new(move || {
        let _ = sender
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_send(());
    });
    (hook, scans)
}

// Objects.

#[test]
fn the_descriptors_read_back_as_written() {
    print_level();
    let names = Names::tagged(&tag());
    let made = objects(&names);
    let user = sys::user_sid().unwrap();
    let cases = [
        (&made.frames, frames_sddl(&user)),
        (&made.readers, readers_sddl(&user)),
        (&made.wake, wake_sddl(&user)),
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
    let _made = objects(&names);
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
    let mut first = objects(&names);
    let mut writer = FramesWriter::init(&first.frames_view).unwrap();
    assert!(writer.write(&mut first.frames_view, &picture(7), || 99));
    assert_eq!(
        Objects::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
    let reader = TestReader::open(&names);
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 2);
    assert_eq!((reader.sequence(1), reader.stamp(1)), (2, 99));
    assert_eq!(reader.pixels(1), picture(7));
}

#[test]
fn a_name_held_by_another_object_type_is_taken() {
    let names = Names::tagged(&tag());
    let _mutex = create_mutex(names.frames()).unwrap();
    assert_eq!(
        Objects::create(&names, &descriptors()).unwrap_err(),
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
        Objects::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
}

#[test]
fn a_taken_wake_name_closes_both_sections_just_made() {
    let names = Names::tagged(&tag());
    let mutex = create_mutex(names.wake()).unwrap();
    assert_eq!(
        Objects::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
    assert!(open_section(names.frames(), FILE_MAP_READ).is_err());
    assert!(open_section(names.readers(), FILE_MAP_READ).is_err());
    drop(mutex);
    assert!(Objects::create(&names, &descriptors()).is_ok());
}

#[test]
fn a_taken_readers_name_closes_the_frames_just_made() {
    let names = Names::tagged(&tag());
    let mutex = create_mutex(names.readers()).unwrap();
    assert_eq!(
        Objects::create(&names, &descriptors()).unwrap_err(),
        CreateError::Taken
    );
    assert!(open_section(names.frames(), FILE_MAP_READ).is_err());
    drop(mutex);
    assert!(Objects::create(&names, &descriptors()).is_ok());
}

#[test]
fn the_frames_section_cannot_be_opened_for_writing() {
    let names = Names::tagged(&tag());
    let _made = objects(&names);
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
    let made = objects(&names);
    readers::init_table(&made.table).unwrap();
    let reader = TestReader::open(&names);
    reader.claim(5, 0xABCD);
    assert_eq!(token_word(&made.table, 5).load(Ordering::SeqCst), 0xABCD);
    sys::set(&reader.wake).unwrap();
    let stop = sys::private_event().unwrap();
    assert_eq!(sys::wait_two(&stop, &made.wake, 0), Waited::Second);
}

#[test]
fn the_frames_section_has_the_layouts_size() {
    let names = Names::tagged(&tag());
    let _made = objects(&names);
    let reader = TestReader::open(&names);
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
    let mut made = objects(&names);
    let mut writer = FramesWriter::init(&made.frames_view).unwrap();
    assert!(writer.write(&mut made.frames_view, &picture(3), || 1));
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
    let made = objects(&names);
    readers::init_table(&made.table).unwrap();
    let ran = at_level(MEDIUM_RID, || {
        let reader = TestReader::open(&names);
        reader.claim(0, 42);
        sys::set(&reader.wake).unwrap();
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
    let _made = objects(&names);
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
    let _made = objects(&names);
    let own = sys::integrity_rid().unwrap();
    let ran = at_level(own, || refuses_descriptor_changes(&names));
    shown(
        "the_user_cannot_change_a_descriptor at the process's level",
        ran,
    );
    let ran = at_level(MEDIUM_RID, || refuses_descriptor_changes(&names));
    shown("the_user_cannot_change_a_descriptor at medium", ran);
}

/// The product's normal case: a host at medium creates the objects, and a
/// reader at medium opens and claims.
#[test]
fn a_medium_host_creates_the_objects() {
    print_level();
    let names = Names::tagged(&tag());
    let ran = at_level(MEDIUM_RID, || {
        let made = objects(&names);
        readers::init_table(&made.table).unwrap();
        for handle in [&made.frames, &made.readers, &made.wake] {
            let read = security_of(handle).unwrap();
            assert_owned_by_the_user(handle);
            assert!(read.contains("D:P("), "read {read}");
            assert!(read.ends_with("(ML;;NW;;;ME)"), "read {read}");
        }
        let reader = TestReader::open(&names);
        reader.claim(1, 9);
        sys::set(&reader.wake).unwrap();
        assert_eq!(token_word(&made.table, 1).load(Ordering::SeqCst), 9);
        let mut camera = camera();
        camera.start().unwrap();
        assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    });
    shown("a_medium_host_creates_the_objects", ran);
}

// The writer, stepped by a reader on the test's thread.

#[test]
fn the_magic_is_stored_last() {
    let names = Names::tagged(&tag());
    let made = objects(&names);
    let reader = TestReader::open(&names);
    let mut before = None;
    let writer = FramesWriter::init_with(&made.frames_view, || {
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
    let mut made = objects(&names);
    let mut writer = FramesWriter::init(&made.frames_view).unwrap();
    let frame: Vec<u8> = (0..PIXEL_BYTES).map(|i| (i % 251) as u8).collect();
    assert!(writer.write(&mut made.frames_view, &frame, || 0x1234_5678_9ABC));
    let reader = TestReader::open(&names);
    let published = reader.header(FRAMES_OFFSET_PUBLISHED);
    assert_eq!(published, 2);
    assert_eq!(reader.sequence(1), published);
    assert_eq!(reader.stamp(1), 0x1234_5678_9ABC);
    assert!(reader.pixels(1) == frame);
}

#[test]
fn a_reader_between_the_two_sequence_stores_sees_a_mismatch() {
    let names = Names::tagged(&tag());
    let mut made = objects(&names);
    let mut writer = FramesWriter::init(&made.frames_view).unwrap();
    let reader = TestReader::open(&names);
    let mut seen = None;
    let written = writer.write_with(
        &mut made.frames_view,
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
    let mut made = objects(&names);
    let mut writer = FramesWriter::init(&made.frames_view).unwrap();
    let reader = TestReader::open(&names);
    for (value, slot, published) in [(1, 1, 2), (2, 2, 4), (3, 0, 6)] {
        assert!(writer.write(&mut made.frames_view, &picture(value), || 1));
        assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), published);
        assert_eq!(reader.sequence(slot), published);
        assert_eq!(reader.pixels(slot), picture(value));
    }
}

#[test]
fn a_frame_of_the_wrong_length_stores_no_word() {
    let names = Names::tagged(&tag());
    let mut made = objects(&names);
    let mut writer = FramesWriter::init(&made.frames_view).unwrap();
    let reader = TestReader::open(&names);
    for len in [0, PIXEL_BYTES - 1, PIXEL_BYTES + 1] {
        assert!(!writer.write(&mut made.frames_view, &vec![1; len], || 1));
    }
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 0);
    for slot in 0..3 {
        assert_eq!((reader.sequence(slot), reader.stamp(slot)), (0, 0));
    }
    assert!(writer.write(&mut made.frames_view, &picture(1), || 1));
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
    let reader = TestReader::open(camera.names());
    assert_eq!(camera.send_with(|_| None), Ok(SendOutcome::NothingToSend));
    assert_eq!(reader.header(FRAMES_OFFSET_PUBLISHED), 0);
    assert_eq!(reader.sequence(1), 0);
    assert_eq!(reader.header(FRAMES_OFFSET_HOST_STATE), HOST_STARTING);
}

#[test]
fn a_foreign_proof_is_fatal_and_the_section_is_unchanged() {
    let mut camera = camera();
    camera.start().unwrap();
    let reader = TestReader::open(camera.names());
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

thread_local! {
    /// The names `failing_spawn` opens, and the reader it keeps open.
    static WATCHED: std::cell::RefCell<Option<Names>> = const { std::cell::RefCell::new(None) };
    static KEPT: std::cell::RefCell<Option<TestReader>> = const { std::cell::RefCell::new(None) };
}

/// A worker start that fails after the frames header is written; it opens
/// the objects first, as a filter could in that window.
fn failing_spawn(_: Arc<readers::Shared>, _: Signals, _: Hook) -> Result<Worker, SysError> {
    WATCHED.with(|names| {
        if let Some(names) = names.borrow().as_ref() {
            KEPT.with(|kept| *kept.borrow_mut() = Some(TestReader::open(names)));
        }
    });
    Err(SysError(8))
}

#[test]
fn a_failed_begin_says_stopping() {
    let tag = tag();
    WATCHED.with(|names| *names.borrow_mut() = Some(Names::tagged(&tag)));
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    camera.set_spawn(failing_spawn);
    assert_eq!(camera.start(), Err(RESTART));
    let reader = KEPT.with(|kept| kept.borrow_mut().take()).unwrap();
    assert_eq!(reader.header(FRAMES_OFFSET_HOST_STATE), HOST_STOPPING);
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
    let reader = TestReader::open(first.names());
    drop(first);
    assert_eq!(reader.header(FRAMES_OFFSET_HOST_STATE), HOST_STOPPING);
    drop(reader);
    let mut second = SectionCamera::with_tag(size(), &tag).unwrap();
    assert_eq!(second.start(), Ok(()));
}

#[test]
fn after_stop_the_session_is_not_feeding_and_the_readers_unknown() {
    let mut camera = camera();
    let (hook, scans) = scan_channel();
    camera.set_hook(hook);
    camera.start().unwrap();
    scans.recv_timeout(BOUND).unwrap();
    assert_eq!(camera.signals().readers(), ReaderCount::Known(0));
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
    let reader = TestReader::open(camera.names());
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
    assert_eq!(signals.session(), SessionState::Unknown);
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
    // The names are free now; the worker's start fails, a system error.
    camera.set_spawn(failing_spawn);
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
    let reader = TestReader::open(camera.names());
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
    let reader = TestReader::open(camera.names());
    let (outcome, sent) = send_fill(&mut camera, 0x5A);
    assert_eq!(outcome, Ok(SendOutcome::Sent));
    assert!(reader.pixels(1) == sent);
    let stamp = reader.stamp(1);
    assert!(stamp > 0 && stamp <= sys::counter());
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

#[test]
fn the_signals_follow_the_table() {
    let tag = tag();
    let mut camera = SectionCamera::with_tag(size(), &tag).unwrap();
    let signals = camera.signals();
    let both = || (signals.session(), signals.readers());
    let not_feeding = (SessionState::NotFeeding, ReaderCount::Unknown);
    assert_eq!(both(), (SessionState::NotStarted, ReaderCount::Unknown));
    let (hook, scans) = scan_channel();
    camera.set_hook(hook);
    camera.set_now(at(0));
    camera.start().unwrap();
    scans.recv_timeout(BOUND).unwrap();
    assert_eq!(both(), (SessionState::NotFeeding, ReaderCount::Known(0)));
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(both(), (SessionState::Unknown, ReaderCount::Known(0)));
    camera.stop();
    assert_eq!(both(), not_feeding);
    let mut holder = SectionCamera::with_tag(size(), &tag).unwrap();
    holder.start().unwrap();
    camera.set_now(at(5000));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(both(), not_feeding);
    camera.set_now(at(7000));
    assert_eq!(camera.start(), Err(WAIT_FOR_DEVICE));
    assert_eq!(both(), (SessionState::NotOwner, ReaderCount::Unknown));
}

// The worker.

/// The worker is told to stop before it starts: one that scans before its
/// first wait scans exactly once; one that waited first would see the stop
/// and never scan.
#[test]
fn the_first_scan_runs_at_once() {
    let shared = shared_for(&Names::tagged(&tag()));
    sys::set(&shared.stop).unwrap();
    let scans = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&scans);
    let hook: Hook = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
    });
    let signals = Signals::new();
    let worker = Worker::spawn(Arc::clone(&shared), signals.clone(), hook).unwrap();
    worker.stop_and_join(&shared);
    assert_eq!(scans.load(Ordering::SeqCst), 1);
    assert_eq!(signals.readers(), ReaderCount::Known(0));
}

/// What a worker shares, made from fresh objects with the table's header.
fn shared_for(names: &Names) -> Arc<readers::Shared> {
    let made = objects(names);
    readers::init_table(&made.table).unwrap();
    Arc::new(readers::Shared {
        table: made.table,
        _readers: made.readers,
        wake: made.wake,
        stop: sys::private_event().unwrap(),
    })
}

#[test]
fn a_claimed_record_is_counted_and_freed_after_the_timeout() {
    let names = Names::tagged(&tag());
    let made = objects(&names);
    readers::init_table(&made.table).unwrap();
    let reader = TestReader::open(&names);
    reader.claim(3, 77);
    let signals = Signals::new();
    let mut memory = ReaderMemory::default();
    readers::step(&made.table, &mut memory, &signals, at(0));
    assert_eq!(signals.readers(), ReaderCount::Known(1));
    readers::step(&made.table, &mut memory, &signals, at(999));
    assert_eq!(signals.readers(), ReaderCount::Known(1));
    readers::step(&made.table, &mut memory, &signals, at(1000));
    assert_eq!(signals.readers(), ReaderCount::Known(0));
    assert_eq!(token_word(&made.table, 3).load(Ordering::SeqCst), 0);
}

#[test]
fn a_record_claimed_anew_is_not_freed() {
    let names = Names::tagged(&tag());
    let made = objects(&names);
    readers::init_table(&made.table).unwrap();
    token_word(&made.table, 2).store(8, Ordering::SeqCst);
    readers::free(&made.table, 2, 7);
    assert_eq!(token_word(&made.table, 2).load(Ordering::SeqCst), 8);
    readers::free(&made.table, 2, 8);
    assert_eq!(token_word(&made.table, 2).load(Ordering::SeqCst), 0);
}

#[test]
fn a_damaged_table_header_gives_unknown() {
    let names = Names::tagged(&tag());
    let made = objects(&names);
    readers::init_table(&made.table).unwrap();
    let signals = Signals::new();
    let mut memory = ReaderMemory::default();
    readers::step(&made.table, &mut memory, &signals, at(0));
    assert_eq!(signals.readers(), ReaderCount::Known(0));
    made.table.word(0).unwrap().store(0, Ordering::SeqCst);
    readers::step(&made.table, &mut memory, &signals, at(100));
    assert_eq!(signals.readers(), ReaderCount::Unknown);
}

#[test]
fn a_panicking_step_gives_unknown() {
    let mut camera = camera();
    camera.set_hook(Arc::new(|| panic!("a scan failed")));
    camera.start().unwrap();
    assert!(wait_until(|| camera.worker_finished() == Some(true)));
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
}

#[test]
fn stop_joins_a_waiting_worker() {
    let mut camera = camera();
    let (hook, scans) = scan_channel();
    camera.set_hook(hook);
    camera.start().unwrap();
    scans.recv_timeout(BOUND).unwrap();
    let shared = camera.shared().unwrap();
    // The worker now waits on its stop event and `Wake`.
    camera.stop();
    // Joined before `stop` returned: nothing holds the handles any more.
    assert!(shared.upgrade().is_none());
}

#[test]
fn stop_wins_over_a_set_wake() {
    let stop = sys::private_event().unwrap();
    let wake = sys::private_event().unwrap();
    sys::set(&wake).unwrap();
    sys::set(&stop).unwrap();
    assert_eq!(sys::wait_two(&stop, &wake, 0), Waited::First);
}

#[test]
fn a_worker_stopped_by_its_event_ends() {
    let names = Names::tagged(&tag());
    let made = objects(&names);
    readers::init_table(&made.table).unwrap();
    let shared = Arc::new(readers::Shared {
        table: made.table,
        _readers: made.readers,
        wake: made.wake,
        stop: sys::private_event().unwrap(),
    });
    let (hook, scans) = scan_channel();
    let worker = Worker::spawn(Arc::clone(&shared), Signals::new(), hook).unwrap();
    scans.recv_timeout(BOUND).unwrap();
    worker.stop_and_join(&shared);
    assert_eq!(Arc::strong_count(&shared), 1);
}

#[test]
fn a_dead_worker_is_replaced_and_frames_keep_going() {
    let mut camera = camera();
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    camera.set_hook(Arc::new(move || {
        if counted.fetch_add(1, Ordering::SeqCst) == 0 {
            panic!("the first worker dies");
        }
    }));
    camera.set_now(at(0));
    camera.start().unwrap();
    assert!(wait_until(|| camera.worker_finished() == Some(true)));
    assert_eq!(camera.signals().readers(), ReaderCount::Unknown);
    camera.set_now(at(1000));
    assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent));
    assert_eq!(camera.spawns(), Some(2));
    assert!(wait_until(|| calls.load(Ordering::SeqCst) >= 2));
    assert!(wait_until(
        || camera.signals().readers() == ReaderCount::Known(0)
    ));
}

#[test]
fn a_worker_that_keeps_dying_is_replaced_at_most_once_a_second() {
    let mut camera = camera();
    camera.set_hook(Arc::new(|| panic!("every worker dies")));
    camera.set_now(at(0));
    camera.start().unwrap();
    for (ms, spawns) in [(500, 1), (999, 1), (1000, 2), (1500, 2), (2000, 3)] {
        assert!(wait_until(|| camera.worker_finished() == Some(true)));
        camera.set_now(at(ms));
        assert_eq!(send_neutral(&mut camera), Ok(SendOutcome::Sent), "{ms}");
        assert_eq!(camera.spawns(), Some(spawns), "{ms}");
    }
}
