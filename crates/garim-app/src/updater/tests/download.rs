// SPDX-License-Identifier: GPL-3.0-or-later
//! The download through a scripted request: each reply gives a status, a
//! location, a declared length and a body that yields scripted chunks and
//! errors, moves the test's clock or runs a check between reads. Files go
//! to a scratch directory of each test's own under the temporary directory.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};
use ureq::http::Uri;

use crate::instance::tests::Scratch;
use crate::platform::OpenHeld;
use crate::updater::download::{
    DOWNLOAD_DEADLINE, DownloadError, SetupWait, Stop, Wanted, download, download_update,
    file_matches, open_file_matches, setup_job, update_file,
};
use crate::updater::manifest::{MAX_PAYLOAD, Target};
use crate::updater::setup::Ended as SetupEnded;
use crate::updater::{FailureKind, Found, GetBody, Opened, Version};

const NAME: &str = "Garim-0.1.1-macos-arm64.zip";
const BUDGET: Duration = Duration::from_secs(30);

type Clock = Rc<Cell<Instant>>;
type Asked = Rc<RefCell<Vec<(String, Duration)>>>;

enum Step {
    Bytes(Vec<u8>),
    Fail(io::ErrorKind),
    Advance(Duration),
    Check(Box<dyn FnMut()>),
}

struct Body {
    steps: VecDeque<Step>,
    clock: Clock,
}

impl Read for Body {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.steps.pop_front() {
                None => return Ok(0),
                Some(Step::Bytes(bytes)) => {
                    assert!(bytes.len() <= buf.len(), "a chunk larger than the read");
                    buf[..bytes.len()].copy_from_slice(&bytes);
                    return Ok(bytes.len());
                }
                Some(Step::Fail(kind)) => return Err(io::Error::from(kind)),
                Some(Step::Advance(by)) => self.clock.set(self.clock.get() + by),
                Some(Step::Check(mut check)) => check(),
            }
        }
    }
}

struct Reply {
    status: u16,
    location: Option<String>,
    length: Option<u64>,
    /// How far the clock moves once this reply's headers are in.
    advance: Duration,
    steps: Vec<Step>,
}

struct Script {
    replies: VecDeque<Reply>,
    asked: Asked,
    clock: Clock,
}

impl GetBody for Script {
    fn open(&mut self, uri: &Uri, remaining: Duration) -> Result<Opened, FailureKind> {
        self.asked.borrow_mut().push((uri.to_string(), remaining));
        let reply = self
            .replies
            .pop_front()
            .expect("a request the script has no reply for");
        self.clock.set(self.clock.get() + reply.advance);
        Ok(Opened {
            status: reply.status,
            location: reply.location,
            length: reply.length,
            body: Box::new(Body {
                steps: reply.steps.into(),
                clock: Rc::clone(&self.clock),
            }),
        })
    }
}

/// A scratch directory, the update directory two levels below it (not
/// made), the test's clock and the requests the script recorded.
struct Fixture {
    _scratch: Scratch,
    dir: PathBuf,
    clock: Clock,
    start: Instant,
    asked: Asked,
}

impl Fixture {
    fn new(name: &str) -> Fixture {
        let scratch = Scratch::new(&format!("download-{name}"));
        fs::create_dir_all(scratch.dir()).unwrap();
        let dir = scratch.dir().join("cache").join("update");
        let start = Instant::now();
        Fixture {
            _scratch: scratch,
            dir,
            clock: Rc::new(Cell::new(start)),
            start,
            asked: Asked::default(),
        }
    }

    fn part(&self) -> PathBuf {
        self.dir.join(format!("{NAME}.part"))
    }

    fn target(&self) -> PathBuf {
        self.dir.join(NAME)
    }

    fn run(&self, wanted: &Wanted<'_>, replies: Vec<Reply>) -> Result<PathBuf, DownloadError> {
        let mut script = self.script(replies);
        self.run_through(wanted, &mut script, &Stop::new())
    }

    fn script(&self, replies: Vec<Reply>) -> Script {
        Script {
            replies: replies.into(),
            asked: Rc::clone(&self.asked),
            clock: Rc::clone(&self.clock),
        }
    }

    /// One download through `get`, with `stop`.
    fn run_through(
        &self,
        wanted: &Wanted<'_>,
        get: &mut dyn GetBody,
        stop: &Stop,
    ) -> Result<PathBuf, DownloadError> {
        let clock = Rc::clone(&self.clock);
        download(
            &self.dir,
            wanted,
            get,
            self.start + BUDGET,
            &move || clock.get(),
            stop,
        )
    }

    fn asked(&self) -> Vec<(String, Duration)> {
        self.asked.borrow().clone()
    }

    /// The names in the update directory, which must exist.
    fn entries(&self) -> Vec<String> {
        fs::read_dir(&self.dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect()
    }
}

/// The signed size and hash of a body.
struct Signed {
    size: u64,
    sha256: String,
}

fn signed(body: &[u8]) -> Signed {
    let sha256 = Sha256::digest(body)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    Signed {
        size: length(body),
        sha256,
    }
}

fn wanted<'a>(file: &'a str, signed: &'a Signed) -> Wanted<'a> {
    wanted_for(Target::MacosArm64, file, signed)
}

fn wanted_for<'a>(target: Target, file: &'a str, signed: &'a Signed) -> Wanted<'a> {
    Wanted {
        version: Version::parse("0.1.1").unwrap(),
        file,
        size: signed.size,
        sha256: &signed.sha256,
        target,
    }
}

/// A Windows target wants a Setup's name and a Mac a zip's: the other
/// ending is refused before anything is asked or made.
#[test]
fn each_target_wants_only_its_own_kind_of_file() {
    let bytes = body(10);
    let good = signed(&bytes);
    let cases = [
        (Target::MacosArm64, "Garim-0.1.1-windows-x64-setup.exe"),
        (Target::WindowsX64, NAME),
        (Target::WindowsArm64, NAME),
    ];
    for (at, (target, file)) in cases.into_iter().enumerate() {
        let fixture = Fixture::new(&format!("target-{at}"));
        let result = fixture.run(&wanted_for(target, file, &good), vec![served(&bytes)]);
        assert_eq!(result, Err(DownloadError::Wanted), "{target:?} {file}");
        assert!(fixture.asked().is_empty(), "{target:?} {file}");
    }
    let fixture = Fixture::new("target-windows");
    let setup = "Garim-0.1.1-windows-x64-setup.exe";
    let result = fixture.run(
        &wanted_for(Target::WindowsX64, setup, &good),
        vec![served(&bytes)],
    );
    assert_eq!(result, Ok(fixture.dir.join(setup)));
}

fn length(body: &[u8]) -> u64 {
    u64::try_from(body.len()).unwrap()
}

fn body(len: usize) -> Vec<u8> {
    (0..len).map(|i| u8::try_from(i % 251).unwrap()).collect()
}

fn chunks(body: &[u8], size: usize) -> Vec<Step> {
    body.chunks(size)
        .map(|chunk| Step::Bytes(chunk.to_vec()))
        .collect()
}

fn ok(length: Option<u64>, steps: Vec<Step>) -> Reply {
    Reply {
        status: 200,
        location: None,
        length,
        advance: Duration::ZERO,
        steps,
    }
}

/// A 200 that declares the body's length and sends it in chunks.
fn served(body: &[u8]) -> Reply {
    ok(Some(length(body)), chunks(body, 50_000))
}

fn redirect(location: &str) -> Reply {
    Reply {
        status: 302,
        location: Some(location.to_owned()),
        length: Some(0),
        advance: Duration::ZERO,
        steps: Vec::new(),
    }
}

/// A realistic address GitHub redirects a release asset to.
const ASSET: &str = "https://release-assets.githubusercontent.com/github-production-release-asset/987654321/0f1e2d3c-4b5a-6978-8796-a5b4c3d2e1f0?sp=r&sv=2018-11-09&sr=b&spr=https&se=2026-12-13T02%3A00%3A00Z&rscd=attachment%3B+filename%3DGarim-0.1.1-macos-arm64.zip&rsct=application%2Foctet-stream&skoid=96c2d410-5711-43a1-aedd-ab1947aa7ab0&sktid=398a6654-997b-47e9-b12b-9515b896b4de&skt=2026-12-13T01%3A00%3A00Z&ske=2026-12-13T02%3A00%3A00Z&sks=b&skv=2018-11-09&sig=AbCdEf0123456789%2Fghij%2BklmnOPQRstuvWXyz%3D&jwt=eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJpc3MiOiJnaXRodWIuY29tIn0.c2lnbmF0dXJl&response-content-disposition=attachment%3B%20filename%3DGarim-0.1.1-macos-arm64.zip&response-content-type=application%2Foctet-stream";

fn not_made(dir: &Path) -> bool {
    !dir.parent().unwrap().exists()
}

#[test]
fn a_good_file_is_written_under_its_name_and_the_part_is_gone() {
    let fixture = Fixture::new("good");
    let bytes = body(200_000);
    let signed = signed(&bytes);
    let path = fixture
        .run(&wanted(NAME, &signed), vec![served(&bytes)])
        .unwrap();
    assert_eq!(path, fixture.target());
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert!(!fixture.part().exists());
    assert_eq!(fixture.entries(), [NAME]);
}

#[test]
fn an_interrupted_read_is_read_again() {
    let fixture = Fixture::new("interrupted");
    let bytes = body(1000);
    let signed = signed(&bytes);
    let steps = vec![
        Step::Bytes(bytes[..400].to_vec()),
        Step::Fail(io::ErrorKind::Interrupted),
        Step::Bytes(bytes[400..].to_vec()),
    ];
    let path = fixture
        .run(&wanted(NAME, &signed), vec![ok(Some(1000), steps)])
        .unwrap();
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn the_first_request_is_the_release_address_of_the_signed_version_and_name() {
    let fixture = Fixture::new("address");
    let bytes = body(10);
    let signed = signed(&bytes);
    fixture
        .run(&wanted(NAME, &signed), vec![served(&bytes)])
        .unwrap();
    assert_eq!(
        fixture.asked(),
        [(
            "https://github.com/ndotcom/garim/releases/download/v0.1.1/Garim-0.1.1-macos-arm64.zip"
                .to_owned(),
            BUDGET
        )]
    );
}

#[test]
fn a_name_that_is_not_a_signed_name_asks_nothing_and_creates_nothing() {
    let bytes = body(10);
    let good = signed(&bytes);
    let upper = Signed {
        size: good.size,
        sha256: good.sha256.to_ascii_uppercase(),
    };
    let empty = Signed {
        size: 0,
        sha256: good.sha256.clone(),
    };
    let huge = Signed {
        size: MAX_PAYLOAD + 1,
        sha256: good.sha256.clone(),
    };
    let cases = [
        ("/x.zip", &good),
        ("../x.zip", &good),
        ("x.zip.part", &good),
        (NAME, &upper),
        (NAME, &empty),
        (NAME, &huge),
    ];
    for (at, (file, signed)) in cases.into_iter().enumerate() {
        let fixture = Fixture::new(&format!("wanted-{at}"));
        let result = fixture.run(&wanted(file, signed), vec![served(&bytes)]);
        assert_eq!(result, Err(DownloadError::Wanted), "{file}");
        assert!(fixture.asked().is_empty(), "{file}");
        assert!(not_made(&fixture.dir), "{file}");
    }
}

#[test]
fn a_name_of_250_bytes_downloads() {
    let fixture = Fixture::new("long-name");
    let name = format!("{}.zip", "a".repeat(246));
    assert_eq!(name.len(), 250);
    let bytes = body(10);
    let signed = signed(&bytes);
    let path = fixture
        .run(&wanted(&name, &signed), vec![served(&bytes)])
        .unwrap();
    assert_eq!(path, fixture.dir.join(&name));
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn a_redirect_is_followed_under_the_host_rule() {
    let fixture = Fixture::new("redirect");
    let bytes = body(10);
    let signed = signed(&bytes);
    let replies = vec![redirect(ASSET), served(&bytes)];
    fixture.run(&wanted(NAME, &signed), replies).unwrap();
    let asked = fixture.asked();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1].0, ASSET);
}

#[test]
fn the_second_request_gets_what_is_left_of_the_deadline() {
    let fixture = Fixture::new("remaining");
    let bytes = body(10);
    let signed = signed(&bytes);
    let mut first = redirect(ASSET);
    first.advance = Duration::from_secs(7);
    fixture
        .run(&wanted(NAME, &signed), vec![first, served(&bytes)])
        .unwrap();
    let remaining: Vec<Duration> = fixture.asked().into_iter().map(|(_, r)| r).collect();
    assert_eq!(remaining, [BUDGET, BUDGET - Duration::from_secs(7)]);
}

#[test]
fn a_redirect_elsewhere_is_refused() {
    let fixture = Fixture::new("elsewhere");
    let bytes = body(10);
    let signed = signed(&bytes);
    let replies = vec![redirect("https://example.com/x.zip"), served(&bytes)];
    let result = fixture.run(&wanted(NAME, &signed), replies);
    assert_eq!(result, Err(DownloadError::Fetch(FailureKind::Redirect)));
    assert_eq!(fixture.asked().len(), 1);
    assert!(not_made(&fixture.dir));
}

#[test]
fn too_many_redirects_are_refused() {
    let fixture = Fixture::new("too-many");
    let bytes = body(10);
    let signed = signed(&bytes);
    let replies = (0..7).map(|_| redirect(ASSET)).collect();
    let result = fixture.run(&wanted(NAME, &signed), replies);
    assert_eq!(result, Err(DownloadError::Fetch(FailureKind::Redirect)));
    assert_eq!(fixture.asked().len(), 6);
    assert!(not_made(&fixture.dir));
}

#[test]
fn a_status_other_than_200_fails() {
    let bytes = body(10);
    let signed = signed(&bytes);
    let mut missing = served(&bytes);
    missing.status = 404;
    let mut nowhere = redirect(ASSET);
    nowhere.location = None;
    for (at, reply) in [missing, nowhere].into_iter().enumerate() {
        let fixture = Fixture::new(&format!("status-{at}"));
        let result = fixture.run(&wanted(NAME, &signed), vec![reply]);
        assert_eq!(result, Err(DownloadError::Fetch(FailureKind::Status)));
        assert!(not_made(&fixture.dir));
    }
}

#[test]
fn a_declared_length_other_than_the_signed_size_ends_it_before_anything_is_created() {
    let bytes = body(10);
    let signed = signed(&bytes);
    for declared in [9, 11, 0] {
        let fixture = Fixture::new(&format!("length-{declared}"));
        let reply = ok(Some(declared), chunks(&bytes, 4));
        let result = fixture.run(&wanted(NAME, &signed), vec![reply]);
        assert_eq!(result, Err(DownloadError::Length), "{declared}");
        assert!(not_made(&fixture.dir), "{declared}");
    }
}

#[test]
fn no_declared_length_goes_on_and_is_still_bounded() {
    let bytes = body(10);
    let signed = signed(&bytes);
    let fixture = Fixture::new("no-length");
    let path = fixture
        .run(&wanted(NAME, &signed), vec![ok(None, chunks(&bytes, 4))])
        .unwrap();
    assert_eq!(fs::read(path).unwrap(), bytes);
    let fixture = Fixture::new("no-length-long");
    let mut longer = bytes.clone();
    longer.push(0);
    let result = fixture.run(&wanted(NAME, &signed), vec![ok(None, chunks(&longer, 4))]);
    assert_eq!(result, Err(DownloadError::TooLong));
    assert!(fixture.entries().is_empty());
}

#[test]
fn one_byte_past_the_signed_size_ends_it() {
    let fixture = Fixture::new("one-past");
    let bytes = body(1000);
    let signed = signed(&bytes);
    // A second name for the `.part`, made before the excess byte is
    // yielded, keeps the file after the call removes the `.part`, so its
    // length shows whether that byte was ever written.
    let (part, spy) = (fixture.part(), fixture.dir.join("spy"));
    let link = spy.clone();
    let steps = vec![
        Step::Bytes(bytes.clone()),
        Step::Check(Box::new(move || fs::hard_link(&part, &link).unwrap())),
        Step::Bytes(vec![0]),
        Step::Check(Box::new(|| panic!("read on after the byte past the size"))),
    ];
    let result = fixture.run(&wanted(NAME, &signed), vec![ok(Some(1000), steps)]);
    assert_eq!(result, Err(DownloadError::TooLong));
    assert_eq!(fs::metadata(&spy).unwrap().len(), signed.size);
    fs::remove_file(&spy).unwrap();
    assert!(fixture.entries().is_empty());
}

#[test]
fn a_short_body_fails_and_removes_the_part() {
    let fixture = Fixture::new("short");
    let bytes = body(1000);
    let signed = signed(&bytes);
    let reply = ok(None, chunks(&bytes[..999], 300));
    let result = fixture.run(&wanted(NAME, &signed), vec![reply]);
    assert_eq!(result, Err(DownloadError::Short));
    assert!(fixture.entries().is_empty());
}

#[test]
fn a_broken_connection_is_a_fetch_error_not_short() {
    let bytes = body(1000);
    let signed = signed(&bytes);
    for kind in [io::ErrorKind::UnexpectedEof, io::ErrorKind::ConnectionReset] {
        let fixture = Fixture::new(&format!("broken-{kind:?}"));
        let steps = vec![Step::Bytes(bytes[..500].to_vec()), Step::Fail(kind)];
        let result = fixture.run(&wanted(NAME, &signed), vec![ok(Some(1000), steps)]);
        assert_eq!(result, Err(DownloadError::Fetch(FailureKind::Connect)));
        assert!(fixture.entries().is_empty());
    }
}

#[test]
fn a_wrong_hash_removes_the_part_and_leaves_no_final_name() {
    let fixture = Fixture::new("hash");
    let bytes = body(1000);
    let mut other = bytes.clone();
    other[999] ^= 1;
    let signed = signed(&other);
    let result = fixture.run(&wanted(NAME, &signed), vec![served(&bytes)]);
    assert_eq!(result, Err(DownloadError::Hash));
    assert!(fixture.entries().is_empty());
}

#[test]
fn the_rename_happens_only_after_the_hash() {
    let fixture = Fixture::new("rename");
    let bytes = body(1000);
    let signed = signed(&bytes);
    let (part, target) = (fixture.part(), fixture.target());
    let steps = vec![
        Step::Bytes(bytes[..600].to_vec()),
        Step::Check(Box::new(move || {
            assert!(part.exists());
            assert!(!target.exists());
        })),
        Step::Bytes(bytes[600..].to_vec()),
    ];
    let path = fixture
        .run(&wanted(NAME, &signed), vec![ok(Some(1000), steps)])
        .unwrap();
    assert_eq!(fs::read(path).unwrap(), bytes);
}

#[test]
fn the_deadline_passing_between_chunks_ends_it() {
    let fixture = Fixture::new("deadline");
    let bytes = body(1000);
    let signed = signed(&bytes);
    let steps = vec![
        Step::Bytes(bytes[..500].to_vec()),
        Step::Advance(BUDGET),
        Step::Bytes(bytes[500..].to_vec()),
    ];
    let result = fixture.run(&wanted(NAME, &signed), vec![ok(Some(1000), steps)]);
    assert_eq!(result, Err(DownloadError::Fetch(FailureKind::Timeout)));
    assert!(fixture.entries().is_empty());
}

/// The deadline passes once every signed byte is on disk (while the last
/// chunk is written, before the read that ends the body): the complete
/// file is kept.
#[test]
fn bytes_complete_then_the_deadline_then_the_end_finishes() {
    let fixture = Fixture::new("complete-then-deadline");
    let bytes = body(1000);
    let signed = signed(&bytes);
    let mut script = Script {
        replies: vec![ok(Some(1000), chunks(&bytes, 500))].into(),
        asked: Rc::clone(&fixture.asked),
        clock: Rc::clone(&fixture.clock),
    };
    let part = fixture.part();
    let deadline = fixture.start + BUDGET;
    let clock = Rc::clone(&fixture.clock);
    let size = signed.size;
    let now = move || {
        let complete = fs::metadata(&part).is_ok_and(|meta| meta.len() == size);
        if complete { deadline } else { clock.get() }
    };
    let path = download(
        &fixture.dir,
        &wanted(NAME, &signed),
        &mut script,
        deadline,
        &now,
        &Stop::new(),
    );
    assert_eq!(path, Ok(fixture.target()));
    assert_eq!(fs::read(fixture.target()).unwrap(), bytes);
    assert_eq!(fixture.entries(), [NAME]);
}

#[test]
fn endless_interrupted_reads_end_at_the_deadline() {
    let fixture = Fixture::new("endless-interrupted");
    let bytes = body(1000);
    let signed = signed(&bytes);
    let mut steps = vec![Step::Bytes(bytes[..500].to_vec()), Step::Advance(BUDGET)];
    steps.extend((0..10_000).map(|_| Step::Fail(io::ErrorKind::Interrupted)));
    steps.push(Step::Check(Box::new(|| {
        panic!("10 000 interrupted reads past the deadline")
    })));
    let result = fixture.run(&wanted(NAME, &signed), vec![ok(Some(1000), steps)]);
    assert_eq!(result, Err(DownloadError::Fetch(FailureKind::Timeout)));
    assert!(fixture.entries().is_empty());
}

#[test]
fn no_time_left_asks_nothing() {
    let fixture = Fixture::new("no-time");
    let bytes = body(10);
    let signed = signed(&bytes);
    fixture.clock.set(fixture.start + BUDGET);
    let result = fixture.run(&wanted(NAME, &signed), vec![served(&bytes)]);
    assert_eq!(result, Err(DownloadError::Fetch(FailureKind::Timeout)));
    assert!(fixture.asked().is_empty());
    assert!(not_made(&fixture.dir));
}

#[test]
fn a_timed_out_read_is_a_timeout() {
    let fixture = Fixture::new("timed-out");
    let bytes = body(1000);
    let signed = signed(&bytes);
    let steps = vec![
        Step::Bytes(bytes[..500].to_vec()),
        Step::Fail(io::ErrorKind::TimedOut),
    ];
    let result = fixture.run(&wanted(NAME, &signed), vec![ok(Some(1000), steps)]);
    assert_eq!(result, Err(DownloadError::Fetch(FailureKind::Timeout)));
    assert!(fixture.entries().is_empty());
}

/// The client's bound on one read (`fetch::STALL_BOUND`) ends a stalled
/// body with a read that times out: a failure a press may meet again, with
/// no file left under either name.
#[test]
fn a_read_that_times_out_is_a_passing_failure_and_leaves_no_file() {
    let fixture = Fixture::new("stalled");
    let bytes = body(1000);
    let signed = signed(&bytes);
    let steps = vec![
        Step::Bytes(bytes[..500].to_vec()),
        Step::Fail(io::ErrorKind::TimedOut),
    ];
    let result = fixture.run(&wanted(NAME, &signed), vec![ok(Some(1000), steps)]);
    let error = result.unwrap_err();
    assert_eq!(error, DownloadError::Fetch(FailureKind::Timeout));
    assert!(!error.refuses_file());
    assert!(!fixture.part().exists());
    assert!(!fixture.target().exists());
}

#[test]
fn an_existing_part_is_not_overwritten() {
    let fixture = Fixture::new("old-part");
    crate::platform::make_private_dir(&fixture.dir).unwrap();
    fs::write(fixture.part(), b"left over").unwrap();
    let bytes = body(10);
    let signed = signed(&bytes);
    let result = fixture.run(&wanted(NAME, &signed), vec![served(&bytes)]);
    assert_eq!(result, Err(DownloadError::File));
    assert_eq!(fs::read(fixture.part()).unwrap(), b"left over");
    assert!(!fixture.target().exists());
}

#[test]
fn an_existing_final_file_is_replaced_only_by_a_verified_one() {
    let fixture = Fixture::new("old-final");
    crate::platform::make_private_dir(&fixture.dir).unwrap();
    fs::write(fixture.target(), b"older").unwrap();
    let bytes = body(1000);
    let mut other = bytes.clone();
    other[0] ^= 1;
    let wrong = signed(&other);
    let result = fixture.run(&wanted(NAME, &wrong), vec![served(&bytes)]);
    assert_eq!(result, Err(DownloadError::Hash));
    assert_eq!(fs::read(fixture.target()).unwrap(), b"older");
    let right = signed(&bytes);
    fixture
        .run(&wanted(NAME, &right), vec![served(&bytes)])
        .unwrap();
    assert_eq!(fs::read(fixture.target()).unwrap(), bytes);
}

#[test]
fn a_rename_that_fails_removes_the_part() {
    let fixture = Fixture::new("rename-fails");
    crate::platform::make_private_dir(&fixture.dir).unwrap();
    // A directory that is not empty cannot be renamed over, on Unix or
    // Windows.
    fs::create_dir(fixture.target()).unwrap();
    fs::write(fixture.target().join("inside"), b"theirs").unwrap();
    let bytes = body(1000);
    let signed = signed(&bytes);
    let result = fixture.run(&wanted(NAME, &signed), vec![served(&bytes)]);
    assert_eq!(result, Err(DownloadError::File));
    assert!(!fixture.part().exists());
    assert_eq!(
        fs::read(fixture.target().join("inside")).unwrap(),
        b"theirs"
    );
    assert_eq!(fixture.entries(), [NAME]);
}

/// A request that stops the download as it is asked, before the `.part`
/// exists.
struct StopOnOpen {
    inner: Script,
    stop: Stop,
}

impl GetBody for StopOnOpen {
    fn open(&mut self, uri: &Uri, remaining: Duration) -> Result<Opened, FailureKind> {
        self.stop.stop();
        self.inner.open(uri, remaining)
    }
}

/// The whole body, then `stop` called inside the read that returns `Ok(0)`:
/// after it no flag is read before the rename or the removal, so only the
/// lock at the step can keep it from being made.
fn stopped_at_the_end(bytes: &[u8], stop: &Stop) -> Reply {
    let stop = stop.clone();
    let mut steps = chunks(bytes, 500);
    steps.push(Step::Check(Box::new(move || stop.stop())));
    ok(Some(length(bytes)), steps)
}

#[test]
fn after_stop_nothing_is_created_renamed_or_removed() {
    let bytes = body(1000);
    let right = signed(&bytes);
    let fixture = Fixture::new("stop-at-open");
    let stop = Stop::new();
    let mut get = StopOnOpen {
        inner: fixture.script(vec![served(&bytes)]),
        stop: stop.clone(),
    };
    let result = fixture.run_through(&wanted(NAME, &right), &mut get, &stop);
    assert_eq!(result, Err(DownloadError::Stopped));
    assert!(not_made(&fixture.dir));

    let fixture = Fixture::new("stop-before-rename");
    let stop = Stop::new();
    let mut get = fixture.script(vec![stopped_at_the_end(&bytes, &stop)]);
    let result = fixture.run_through(&wanted(NAME, &right), &mut get, &stop);
    assert_eq!(result, Err(DownloadError::Stopped));
    assert_eq!(fixture.entries(), [format!("{NAME}.part")]);

    let mut other = bytes.clone();
    other[0] ^= 1;
    let wrong = signed(&other);
    let fixture = Fixture::new("stop-before-removal");
    let stop = Stop::new();
    let mut get = fixture.script(vec![stopped_at_the_end(&bytes, &stop)]);
    let result = fixture.run_through(&wanted(NAME, &wrong), &mut get, &stop);
    assert_eq!(result, Err(DownloadError::Hash));
    assert_eq!(fixture.entries(), [format!("{NAME}.part")]);
}

/// A body whose first read tells the test it was entered, then waits until
/// the test lets it go and gives one byte.
struct Held {
    entered: std::sync::mpsc::Sender<()>,
    release: std::sync::mpsc::Receiver<()>,
}

impl Read for Held {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let _ = self.entered.send(());
        let _ = self.release.recv();
        buf[0] = 0;
        Ok(1)
    }
}

struct HeldGet(Option<Held>);

impl GetBody for HeldGet {
    fn open(&mut self, _uri: &Uri, _remaining: Duration) -> Result<Opened, FailureKind> {
        Ok(Opened {
            status: 200,
            location: None,
            length: Some(1000),
            body: Box::new(self.0.take().expect("one request")),
        })
    }
}

#[test]
fn stop_returns_while_a_read_is_blocked() {
    let fixture = Fixture::new("stop-blocked");
    let bytes = body(1000);
    let right = signed(&bytes);
    let (entered, was_entered) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let stop = Stop::new();
    let (dir, job_stop, start) = (fixture.dir.clone(), stop.clone(), fixture.start);
    let job = std::thread::spawn(move || {
        let mut get = HeldGet(Some(Held {
            entered,
            release: released,
        }));
        let wanted = wanted(NAME, &right);
        download(
            &dir,
            &wanted,
            &mut get,
            start + BUDGET,
            &|| start,
            &job_stop,
        )
    });
    was_entered.recv().unwrap();
    stop.stop();
    release.send(()).unwrap();
    assert_eq!(job.join().unwrap(), Err(DownloadError::Stopped));
    assert_eq!(fixture.entries(), [format!("{NAME}.part")]);
}

#[test]
fn a_stopped_download_ends_as_stopped() {
    let fixture = Fixture::new("stopped-first");
    let bytes = body(10);
    let right = signed(&bytes);
    let stop = Stop::new();
    stop.stop();
    let mut get = fixture.script(vec![served(&bytes)]);
    let result = fixture.run_through(&wanted(NAME, &right), &mut get, &stop);
    assert_eq!(result, Err(DownloadError::Stopped));
    assert!(fixture.asked().is_empty());
    assert!(not_made(&fixture.dir));
}

#[test]
fn a_download_that_was_not_stopped_behaves_as_before() {
    let fixture = Fixture::new("not-stopped");
    let bytes = body(1000);
    let right = signed(&bytes);
    let mut get = fixture.script(vec![served(&bytes)]);
    let result = fixture.run_through(&wanted(NAME, &right), &mut get, &Stop::new());
    assert_eq!(result, Ok(fixture.target()));
    assert_eq!(fixture.entries(), [NAME]);
}

/// The found version's file is what is asked for: the release address of
/// its version and name, with the whole deadline; its size and hash are
/// the ones checked.
#[test]
fn the_signed_name_size_and_hash_are_what_is_asked_for() {
    let version = Version::parse("0.3.0").unwrap();
    let file = update_file(&Found::scripted(version, true)).unwrap();
    assert_eq!(file.version, version);
    assert_eq!(file.name, "Garim-0.3.0-macos-arm64.zip");
    assert_eq!(file.target, Target::MacosArm64);
    assert_eq!(
        (file.size, file.sha256.as_str()),
        (7, "0".repeat(64).as_str())
    );
    assert!(update_file(&Found::scripted(version, false)).is_none());
    let fixture = Fixture::new("update-file");
    let mut get = fixture.script(vec![served(&body(7))]);
    let clock = Rc::clone(&fixture.clock);
    let result = download_update(
        &fixture.dir,
        &file,
        &mut get,
        &move || clock.get(),
        &Stop::new(),
    );
    assert_eq!(result, Err(DownloadError::Hash));
    assert_eq!(
        fixture.asked(),
        [(
            "https://github.com/ndotcom/garim/releases/download/v0.3.0/Garim-0.3.0-macos-arm64.zip"
                .to_owned(),
            DOWNLOAD_DEADLINE
        )]
    );
}

/// The body of `impl <name> for Fetch` in `fetch.rs`, from its line to the
/// first line that closes it, read by lines from normalised text.
fn fetch_impl(name: &str) -> Vec<String> {
    let text = include_str!("../fetch.rs").replace("\r\n", "\n");
    let head = format!("impl {name} for Fetch {{");
    let lines: Vec<&str> = text.lines().collect();
    let start = lines.iter().position(|line| *line == head).unwrap();
    lines[start..]
        .iter()
        .take_while(|line| **line != "}")
        .map(|line| (*line).to_owned())
        .collect()
}

#[test]
fn the_deadline_and_the_stall_bound_are_what_the_plan_names() {
    assert_eq!(DOWNLOAD_DEADLINE, Duration::from_secs(20 * 60));
    assert_eq!(crate::updater::fetch::STALL_BOUND, Duration::from_secs(60));
    let per_read = ".timeout_per_read(Some(STALL_BOUND))";
    let sets = |name| fetch_impl(name).iter().any(|line| line.contains(per_read));
    assert!(sets("GetBody"));
    assert!(!sets("Get"));
    // The same reading of a CRLF checkout.
    let crlf = "impl Get for Fetch {\r\n    x\r\n}\r\n".replace("\r\n", "\n");
    assert_eq!(crlf.lines().next(), Some("impl Get for Fetch {"));
}

/// Only the update's library touches the file work: the window wires the
/// install's machine and shows its states, and reaches the download, the
/// conditions and the install only through the re-exports of
/// `updater/mod.rs` (`SEAM_LINES`, each matched whole, and the
/// `pub(crate) use install::…` lines, which name no guarded name). So the
/// window may name `standing`, the keeper's `readers_taken`,
/// `Install::new`, `launch_installed_bundle` (the launch of the installed
/// bundle is a seam of the window's install) and `AtPath` (the last
/// window's two texts); that these names are unguarded in every other
/// file too is the cost. Everything else stays guarded: the library's own
/// parts (`download::`, `Wanted`, `Opened`, the private directory's
/// makers), the conditions' paths, the place's parts, the unpack, the
/// bundle check, the swap and its outcomes (`Swapped`: a job's answer
/// passes from the worker to the machine unopened), the environment of an
/// update's start, and the module path `updater::install`. The jobs run
/// with the product's tools behind `updater::run_job`, in the library's
/// own file. `platform/mod.rs` is skipped whole; the one function there
/// that takes a marker, `event_loop_hook`, is pinned by a test of its own.
/// The sweep of the update directory is called at a start through
/// `clear_update_leftovers`, defined there too; that one call is pinned by
/// `the_leftovers_are_cleared_from_one_place`. The place is read only
/// through `platform::place_of_this_copy`, and the window (on a press, or
/// by itself with 자동 업데이트 on) reaches the download only through
/// `download_update`, `update_file`, `Stop`, `UpdateFile` and
/// `DownloadError`, re-exported there, and the client's maker
/// `make_get_body`; so `GetBody` and `DownloadError` are not guarded
/// names. The window also names the unattended install's idle count
/// (`IdleMinutes`, `Gaps`) from `updater::schedule`, which is not file
/// work and is not guarded.
#[test]
fn the_window_never_names_the_file_work() {
    let files = product_files();
    assert!(files.iter().any(|(name, _)| name == "updater/mod.rs"));
    let found = callers(&files);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// The crate's `src` and `examples` files, as (path, text).
fn product_files() -> Vec<(String, String)> {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&crate_dir.join("src"), "", &mut files);
    rust_files(&crate_dir.join("examples"), "examples/", &mut files);
    files
}

/// The sweep's entry, spelled in two pieces so this file's text does not
/// hold it whole.
const CLEAR_ENTRY: &str = concat!("clear_update_", "leftovers");

/// The sweep of the update directory is started from one place: only
/// `main.rs` names its entry, once for a window start's own sweep and once
/// as the seam the window calls when a camera start's window is first
/// opened; nothing else in the product names it but its definition in
/// `platform/mod.rs`. A call written in another file is caught, and one in
/// a test file or a test module is not counted.
#[test]
fn the_leftovers_are_cleared_from_one_place() {
    let expected = [
        format!("main.rs: garim_app::platform::{CLEAR_ENTRY}()"),
        format!("main.rs: clear_leftovers: garim_app::platform::{CLEAR_ENTRY},"),
        format!("platform/mod.rs: pub fn {CLEAR_ENTRY}() -> SweepHandle {{"),
    ];
    let mut files = product_files();
    assert_eq!(leftover_clearers(&files), expected);
    let planted = format!("fn f() {{\n    crate::platform::{CLEAR_ENTRY}();\n}}\n");
    let in_test_module = format!("fn x() {{}}\n#[cfg(test)]\nmod tests {{\n{planted}}}\n");
    let after_a_declaration = format!("#[cfg(test)]\nmod helper;\n{planted}");
    files.push(("start.rs".to_owned(), planted.replace('\n', "\r\n")));
    files.push(("keeper.rs".to_owned(), in_test_module));
    files.push(("updater/tests/wire.rs".to_owned(), planted));
    files.push(("window/app.rs".to_owned(), after_a_declaration));
    let found = leftover_clearers(&files);
    let call = format!("crate::platform::{CLEAR_ENTRY}();");
    assert_eq!(
        found[3..],
        [
            format!("start.rs: {call}"),
            format!("window/app.rs: {call}")
        ],
        "{found:?}"
    );
}

/// The place's reader, spelled in two pieces so this file's text does not
/// hold it whole.
const PLACE_ENTRY: &str = concat!("place_of_", "this_copy");

/// The place of this copy is read from one place: its definition in
/// `platform/mod.rs` and the one line of the window that names it, as the
/// default of the window's reader. The bare name is matched, so a second
/// use written in another file is caught, a renaming import among them,
/// and one in a test file is not counted.
#[test]
fn the_place_of_this_copy_is_read_from_one_place() {
    let expected = [
        format!("platform/mod.rs: pub(crate) fn {PLACE_ENTRY}() -> Option<Place> {{"),
        format!("window/app.rs: read_place: Arc::new(platform::{PLACE_ENTRY}),"),
    ];
    let mut files = product_files();
    assert_eq!(lines_naming(&files, &[PLACE_ENTRY]), expected);
    let planted = format!("fn f() {{\n    let place = crate::platform::{PLACE_ENTRY}();\n}}\n");
    let renamed = format!("use crate::platform::{{{PLACE_ENTRY} as read}};\n");
    files.push(("start.rs".to_owned(), planted.replace('\n', "\r\n")));
    files.push(("pipeline/segment.rs".to_owned(), renamed));
    files.push(("window/app/tests.rs".to_owned(), planted));
    let found = lines_naming(&files, &[PLACE_ENTRY]);
    assert_eq!(
        found[2..],
        [
            format!("start.rs: let place = crate::platform::{PLACE_ENTRY}();"),
            format!("pipeline/segment.rs: use crate::platform::{{{PLACE_ENTRY} as read}};"),
        ],
        "{found:?}"
    );
}

/// [`lines_naming`] for the sweep's entry.
fn leftover_clearers(files: &[(String, String)]) -> Vec<String> {
    lines_naming(files, &[CLEAR_ENTRY])
}

/// The code lines of `files` (path, text) that hold any of `names`, as
/// `path: line`, trimmed. Skipped: paths with a `tests` component or named
/// `tests.rs`, comment lines, and the rest of a file from a line
/// `#[cfg(test)]` followed by the line `mod tests {` (or `pub(crate) mod
/// tests {`, the form `instance.rs` and two files of `examples/` use). A
/// test-only declaration such as `mod helper;` does not end the reading:
/// product code may follow it.
fn lines_naming(files: &[(String, String)], names: &[&str]) -> Vec<String> {
    let mut found = Vec::new();
    for (name, text) in files {
        let in_tests = name
            .split('/')
            .any(|part| part == "tests" || part == "tests.rs");
        if in_tests {
            continue;
        }
        let text = text.replace("\r\n", "\n");
        let lines: Vec<&str> = text.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            let test_module = *line == "#[cfg(test)]"
                && lines.get(at + 1).is_some_and(|next| {
                    *next == "mod tests {" || *next == "pub(crate) mod tests {"
                });
            if test_module {
                break;
            }
            let trimmed = line.trim();
            let named = names.iter().any(|name| trimmed.contains(name));
            if !trimmed.starts_with("//") && named {
                found.push(format!("{name}: {trimmed}"));
            }
        }
    }
    found
}

#[test]
fn the_scan_sees_a_caller() {
    let call = "fn a() {\n    let _ = crate::updater::download::DownloadError::File;\n}\n";
    let in_tests =
        "fn x() {}\n#[cfg(test)]\nmod tests {\n    use crate::updater::download::Wanted;\n}\n";
    let open =
        "    fn open(&mut self, uri: &Uri, remaining: Duration) -> Result<Opened, FailureKind>;";
    // An allowed re-export that grows by one guarded name is caught: the
    // allowances are matched whole.
    let widened = "pub(crate) use download::{DownloadError, Stop, UpdateFile, Wanted, download_update, update_file};";
    // So is the install's allowed re-export grown by one guarded name.
    let widened_install =
        "pub(crate) use conditions::{Asked as InstallAsked, Blocked, Snapshot, Wanted, standing};";
    let seam = format!(
        "mod fetch;\nmod download;\nmod install;\n\
         pub(crate) use manifest::name_rule as update_file_rule;\n\
         pub(crate) use conditions::{{Host, Place, shown as state_shown}};\n\
         pub(crate) use conditions::{{Extension, Fetched, RunFacts, extension_decides}};\n\
         pub(crate) use download::{{DownloadError, Stop, UpdateFile, download_update, update_file}};\n\
         pub(crate) use conditions::{{Asked as InstallAsked, Blocked, Snapshot, standing}};\n\
         pub(crate) use install::{{Ended, Failure, Inputs, Install, Job, NotBegun, Outcome, Why, Zip}};\n\
         pub(crate) use install::{{Parts as InstallParts, remove_update_zip, run_job}};\n\
         pub(crate) use install::{{AfterEnd, OverFacts, ended_shown, install_over}};\n\
         {widened}\n\
         {widened_install}\n\
         pub(crate) trait GetBody {{\n{open}\n}}\n\
         pub(crate) struct Opened {{\n    pub(crate) body: Box<dyn io::Read>,\n}}\n\
         fn after() -> Opened {{}}\n\
         fn through() {{\n    let opened = fetch.open(&uri, left)?;\n}}\n"
    );
    let opens_a_file = "fn read() {\n    let file = options.open(path)?;\n}\n";
    let place = "fn b() {\n    let place = crate::platform::install_place(&exe, &dir);\n}\n";
    // A constant of the build that reads nothing: the window names it.
    let offered = "fn ba() {\n    let offered = platform::update_offered(desktop.system);\n}\n";
    let taken = "fn c() {\n    let (count, at) = keeper.readers_taken();\n}\n";
    let defined =
        "    pub fn readers_taken(&self) -> (ReaderCount, Option<Instant>) {\n        x\n    }\n";
    let swept = "fn d() {\n    let swept = crate::platform::update_dir::sweep(&dir, rule);\n}\n";
    let reexported = "fn d() {\n    let swept = crate::platform::sweep(&dir, rule);\n}\n";
    let helper = "fn e() {\n    if !may_sweep(grandparent, parent, &dir) {}\n}\n";
    let dir = "fn f() {\n    let dir = update_dir();\n}\n";
    let rule = "fn g() {\n    let rule = crate::updater::update_file_rule(target);\n}\n";
    let imported = "use super::update_dir::{sweep, Swept};\n";
    let unpacked = "fn h() {\n    let app = unpack_update(&zip, &dir, &mut tools)?;\n}\n";
    let ran = "fn i() {\n    let tools: &mut dyn RunTool = &mut SystemTools;\n}\n";
    let removed = "fn j() {\n    let gone = remove_tree(&new);\n}\n";
    let entry = "fn k() {\n    let checked = crate::platform::check_update_bundle_at(&app, &expected);\n}\n";
    let refusal = "fn l() {\n    let refused: BundleRefusal = refusal;\n}\n";
    let expected = "fn m() {\n    let expected = UpdateExpected::held(&verdict, &version);\n}\n";
    let inner =
        "fn n() {\n    let checked = update_bundle::check_update_bundle(a, e, s, t, c);\n}\n";
    let signature = "fn o() {\n    let signature: CheckSignature<'_> = &check;\n}\n";
    let version = "fn p() {\n    let system = system_version();\n}\n";
    let version_defined = "pub(super) fn system_version() -> [u32; 3] {\n    [0; 3]\n}\n";
    let swapped =
        "fn q() {\n    let swapped = crate::platform::swap_update_bundle(&dir, &expected);\n}\n";
    let outcome = "fn r() {\n    let done: Swapped = swapped;\n}\n";
    let inner_swap = "fn s() {\n    let at = update_swap::AtPath::Unknown;\n}\n";
    let mover = "fn t() {\n    let moves = &mut SystemRename;\n}\n";
    let made = "fn u() {\n    let made = create_new_dir(&old);\n}\n";
    let launched =
        "fn v() {\n    crate::platform::launch_installed_bundle(start, false, done);\n}\n";
    let launch_defined =
        "pub(super) fn launch_installed_bundle(\n    environment: Vec<(String, String)>,\n) {\n}\n";
    let launch_through =
        "fn w() {\n    super::launch_installed_bundle(environment, activate, done);\n}\n";
    let environment =
        "fn x() {\n    let pairs = update_environment(std::env::vars_os(), start);\n}\n";
    let read_word = "fn y() {\n    if marker.update_start.is_some() {}\n}\n";
    let start_type = "fn z() {\n    let start = UpdateStart::Pressed;\n}\n";
    let sequence = "use crate::updater::install::Zip;\n";
    let machine = "fn ia() {\n    let install = Install::new(wait);\n}\n";
    let unpack_entry =
        "fn ib() {\n    let app = crate::platform::unpack_update_at(&zip, &dir);\n}\n";
    let discard = "fn ic() {\n    let gone = crate::platform::discard_unpacked(&dir);\n}\n";
    let rehash = "fn id() {\n    let same = file_matches(&zip, &hash)?;\n}\n";
    let at_path = "fn ie() {\n    let at = AtPath::Nothing;\n}\n";
    let at_path_import = "use crate::platform::AtPath;\n";
    let at_path_braced = "use crate::platform::{AtPath, Launch};\n";
    let put_back = "fn if_() {\n    let why: PutBackFor = reason;\n}\n";
    let in_place = "fn ig() {\n    let refusal = InPlaceRefusal::Links;\n}\n";
    let unmoved = "fn ih() {\n    let unmoved = Unmoved::NoRoom;\n}\n";
    let unpack_error = "fn ii() {\n    let error = UnpackError::Tool;\n}\n";
    let at_path_param = "fn ik(at: AtPath) {}\n";
    let at_path_generic = "fn il() {\n    let at: Option<AtPath> = None;\n}\n";
    let at_path_argument = "fn im() {\n    take(AtPath);\n}\n";
    let writable =
        "fn ij() {\n    NSFileManager::defaultManager().isWritableFileAtPath(&path);\n}\n";
    let elsewhere = format!("pub(crate) trait Other {{\n{open}\n}}\n");
    // The CoreML cache shares the update's private-directory maker and tree
    // remover, and nothing else; its own sweep is not the update's.
    let shared = "fn ja() {\n    super::make_private_dir(coreml)?;\n    \
                  Ok(meta) if meta.is_dir() => super::update_dir::remove_tree(path),\n    \
                  let at = update_swap::AtPath::Unknown;\n    \
                  super::make_private_dir(&dir)?; let w = Wanted::new();\n}\n";
    let own_sweep = "fn jb() {\n    let swept = crate::platform::sweep_siblings(coreml, &name);\n    \
                     let swept = crate::platform::sweep(&dir, rule);\n}\n";
    let sweep_used = "use crate::platform::sweep;\n";
    // The window's install: what it may name and what it may not.
    let swapped_answer = "fn ka() {\n    let answer = Outcome::Swapped(swapped);\n}\n";
    let window_standing = "fn kb() {\n    let held = standing(asked, &snapshot);\n}\n";
    let window_run_job = "fn kc() {\n    let run = crate::updater::run_job;\n}\n";
    let window_module = "use crate::updater::install::Install;\n";
    let crlf = |text: &str| text.replace('\n', "\r\n");
    let files: Vec<(String, String)> = [
        ("settings.rs", call.to_owned()),
        ("settings.rs", opens_a_file.to_owned()),
        ("window/app.rs", place.to_owned()),
        ("window/app.rs", offered.to_owned()),
        ("window/app.rs", taken.to_owned()),
        ("keeper.rs", defined.to_owned()),
        ("start.rs", swept.to_owned()),
        ("start.rs", reexported.to_owned()),
        ("start.rs", helper.to_owned()),
        ("start.rs", dir.to_owned()),
        ("start.rs", rule.to_owned()),
        ("platform/macos.rs", imported.to_owned()),
        ("platform/update_dir.rs", swept.to_owned()),
        ("start.rs", unpacked.to_owned()),
        ("start.rs", ran.to_owned()),
        ("start.rs", removed.to_owned()),
        ("platform/update_unpack.rs", unpacked.to_owned()),
        ("platform/update_unpack.rs", removed.to_owned()),
        ("start.rs", entry.to_owned()),
        ("start.rs", refusal.to_owned()),
        ("start.rs", expected.to_owned()),
        ("platform/macos.rs", inner.to_owned()),
        ("platform/macos.rs", signature.to_owned()),
        ("platform/macos.rs", version.to_owned()),
        ("platform/macos.rs", version_defined.to_owned()),
        ("platform/update_bundle.rs", inner.to_owned()),
        ("platform/update_bundle.rs", expected.to_owned()),
        ("start.rs", swapped.to_owned()),
        ("start.rs", outcome.to_owned()),
        ("platform/macos.rs", inner_swap.to_owned()),
        ("platform/macos.rs", mover.to_owned()),
        ("platform/macos.rs", made.to_owned()),
        ("platform/update_swap.rs", made.to_owned()),
        ("platform/update_swap.rs", mover.to_owned()),
        ("start.rs", launched.to_owned()),
        ("platform/macos.rs", launch_defined.to_owned()),
        ("platform/macos.rs", launch_through.to_owned()),
        ("start.rs", environment.to_owned()),
        ("main.rs", read_word.to_owned()),
        ("window/app.rs", start_type.to_owned()),
        ("platform/mod.rs", launched.to_owned()),
        ("window/app.rs", sequence.to_owned()),
        ("window/app.rs", machine.to_owned()),
        ("start.rs", unpack_entry.to_owned()),
        ("start.rs", discard.to_owned()),
        ("start.rs", rehash.to_owned()),
        ("start.rs", at_path.to_owned()),
        ("start.rs", at_path_import.to_owned()),
        ("start.rs", at_path_braced.to_owned()),
        ("start.rs", at_path_param.to_owned()),
        ("start.rs", at_path_generic.to_owned()),
        ("start.rs", at_path_argument.to_owned()),
        ("start.rs", put_back.to_owned()),
        ("start.rs", in_place.to_owned()),
        ("start.rs", unmoved.to_owned()),
        ("start.rs", unpack_error.to_owned()),
        ("platform/macos.rs", writable.to_owned()),
        ("updater/mod.rs", "mod install;\n".to_owned()),
        ("updater/install.rs", machine.to_owned()),
        ("window/crlf.rs", crlf(call)),
        (
            "comment.rs",
            "// download::download is not called here\n".to_owned(),
        ),
        ("in_tests.rs", in_tests.to_owned()),
        ("in_tests_crlf.rs", crlf(in_tests)),
        ("updater/mod.rs", seam.clone()),
        ("updater/other.rs", crlf(&elsewhere)),
        ("updater/download.rs", call.to_owned()),
        ("updater/fetch.rs", seam.clone()),
        ("platform/mod.rs", call.to_owned()),
        ("updater/tests/wire.rs", call.to_owned()),
        ("window/app/tests.rs", call.to_owned()),
        ("platform/coreml_cache.rs", shared.to_owned()),
        ("pipeline/segment.rs", own_sweep.to_owned()),
        ("pipeline/segment.rs", sweep_used.to_owned()),
        ("window/app/install.rs", swapped_answer.to_owned()),
        ("window/app/install.rs", window_standing.to_owned()),
        ("window/app/install.rs", window_run_job.to_owned()),
        ("window/app/install.rs", crlf(window_module)),
    ]
    .into_iter()
    .map(|(name, text)| (name.to_owned(), text))
    .collect();
    let caught = "let _ = crate::updater::download::DownloadError::File;";
    assert_eq!(
        callers(&files),
        [
            format!("settings.rs: {caught}"),
            "window/app.rs: let place = crate::platform::install_place(&exe, &dir);".to_owned(),
            "start.rs: let swept = crate::platform::update_dir::sweep(&dir, rule);".to_owned(),
            "start.rs: let swept = crate::platform::sweep(&dir, rule);".to_owned(),
            "start.rs: let dir = update_dir();".to_owned(),
            "start.rs: let rule = crate::updater::update_file_rule(target);".to_owned(),
            "platform/macos.rs: use super::update_dir::{sweep, Swept};".to_owned(),
            "start.rs: let app = unpack_update(&zip, &dir, &mut tools)?;".to_owned(),
            "start.rs: let tools: &mut dyn RunTool = &mut SystemTools;".to_owned(),
            "start.rs: let gone = remove_tree(&new);".to_owned(),
            "start.rs: let checked = crate::platform::check_update_bundle_at(&app, &expected);"
                .to_owned(),
            "start.rs: let refused: BundleRefusal = refusal;".to_owned(),
            "start.rs: let expected = UpdateExpected::held(&verdict, &version);".to_owned(),
            "platform/macos.rs: let checked = update_bundle::check_update_bundle(a, e, s, t, c);"
                .to_owned(),
            "platform/macos.rs: let signature: CheckSignature<'_> = &check;".to_owned(),
            "platform/macos.rs: let system = system_version();".to_owned(),
            "start.rs: let swapped = crate::platform::swap_update_bundle(&dir, &expected);"
                .to_owned(),
            "start.rs: let done: Swapped = swapped;".to_owned(),
            "platform/macos.rs: let at = update_swap::AtPath::Unknown;".to_owned(),
            "platform/macos.rs: let moves = &mut SystemRename;".to_owned(),
            "platform/macos.rs: let made = create_new_dir(&old);".to_owned(),
            "start.rs: let pairs = update_environment(std::env::vars_os(), start);".to_owned(),
            "window/app.rs: use crate::updater::install::Zip;".to_owned(),
            "start.rs: let app = crate::platform::unpack_update_at(&zip, &dir);".to_owned(),
            "start.rs: let gone = crate::platform::discard_unpacked(&dir);".to_owned(),
            "start.rs: let same = file_matches(&zip, &hash)?;".to_owned(),
            "start.rs: let why: PutBackFor = reason;".to_owned(),
            "start.rs: let refusal = InPlaceRefusal::Links;".to_owned(),
            "start.rs: let unmoved = Unmoved::NoRoom;".to_owned(),
            "start.rs: let error = UnpackError::Tool;".to_owned(),
            format!("window/crlf.rs: {caught}"),
            format!("updater/mod.rs: {widened}"),
            format!("updater/mod.rs: {widened_install}"),
            "updater/mod.rs: fn after() -> Opened {}".to_owned(),
            "updater/mod.rs: let opened = fetch.open(&uri, left)?;".to_owned(),
            format!("updater/other.rs: {}", open.trim()),
            "platform/coreml_cache.rs: let at = update_swap::AtPath::Unknown;".to_owned(),
            "platform/coreml_cache.rs: super::make_private_dir(&dir)?; let w = Wanted::new();"
                .to_owned(),
            "pipeline/segment.rs: let swept = crate::platform::sweep(&dir, rule);".to_owned(),
            "pipeline/segment.rs: use crate::platform::sweep;".to_owned(),
            "window/app/install.rs: let answer = Outcome::Swapped(swapped);".to_owned(),
            "window/app/install.rs: use crate::updater::install::Install;".to_owned(),
        ]
    );
}

/// Every `.rs` file under `dir`, with its path below `dir` (separated by
/// `/`, after `prefix`) and its text.
fn rust_files(dir: &Path, prefix: &str, out: &mut Vec<(String, String)>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let name = format!("{prefix}{}", path.file_name().unwrap().to_str().unwrap());
        if path.is_dir() {
            rust_files(&path, &format!("{name}/"), out);
        } else if name.ends_with(".rs") {
            out.push((name, fs::read_to_string(&path).unwrap()));
        }
    }
}

/// The lines of `files` (path, text) that name the download library, the
/// conditions' paths or the install's file work, or under `updater/` call
/// `.open(`, as
/// `path: line`. Skipped: paths with a `tests` component or named
/// `tests.rs`, the libraries' own nine files, comment lines, lines that
/// only define a name (`calling_lines`), and the rest of a file from a
/// line `#[cfg(test)]` followed by `mod tests {`. In `updater/mod.rs` the
/// declarations are allowed: the line `mod download;`, the re-exports of
/// `SEAM_LINES`, each matched whole, and the blocks of
/// `trait GetBody` and `struct Opened` to their closing `}`. In
/// `platform/coreml_cache.rs` a line's calls of `super::make_private_dir(`
/// and `super::update_dir::remove_tree(` are allowed and nothing else of
/// that file is: these two are the private-directory maker and the tree
/// remover the CoreML cache shares with the update directory.
fn callers(files: &[(String, String)]) -> Vec<String> {
    const OWN: [&str; 9] = [
        "updater/download.rs",
        "updater/fetch.rs",
        "updater/conditions.rs",
        "updater/install.rs",
        "platform/mod.rs",
        "platform/update_dir.rs",
        "platform/update_unpack.rs",
        "platform/update_bundle.rs",
        "platform/update_swap.rs",
    ];
    let mut found = Vec::new();
    for (name, text) in files {
        let in_tests = name
            .split('/')
            .any(|part| part == "tests" || part == "tests.rs");
        if in_tests || OWN.contains(&name.as_str()) {
            continue;
        }
        let seam = name == "updater/mod.rs";
        let updater = name.starts_with("updater/");
        let shared = name == "platform/coreml_cache.rs";
        let only_shared = |line: &String| {
            let rest = line
                .replace("super::make_private_dir(", "")
                .replace("super::update_dir::remove_tree(", "");
            shared && calling_lines(&rest, false, false).is_empty()
        };
        found.extend(
            calling_lines(&text.replace("\r\n", "\n"), seam, updater)
                .into_iter()
                .filter(|line| !only_shared(line))
                .map(|line| format!("{name}: {line}")),
        );
    }
    found
}

/// The re-exports of `updater/mod.rs` the scan allows, each matched whole:
/// what 버전 shows reaches the conditions through these names only, the
/// window's download reaches the library through the fourth's, and the
/// window's install reaches the conditions through the fifth's; the
/// window's Windows Setup thread reaches its work through the sixth's.
const SEAM_LINES: [&str; 6] = [
    "pub(crate) use manifest::name_rule as update_file_rule;",
    "pub(crate) use conditions::{Host, Place, shown as state_shown};",
    "pub(crate) use conditions::{Extension, Fetched, RunFacts, extension_decides};",
    "pub(crate) use download::{DownloadError, Stop, UpdateFile, download_update, update_file};",
    "pub(crate) use conditions::{Asked as InstallAsked, Blocked, Snapshot, standing};",
    "pub(crate) use download::setup_job;",
];

/// The trimmed lines of one file's `text` that name the library; `seam`
/// allows the declarations of `updater/mod.rs`. In a file of the updater
/// (`updater`), where a `Fetch` is in reach, a call `.open(` is one too:
/// a call through the seam need not name any of the library's items.
/// A line that holds `fn <name>(` for the name it matched defines that
/// name, and is not a call: the readers this scan guards live in files
/// it must still read for callers (`keeper.rs`, `platform/macos.rs`), so
/// those files cannot be skipped whole. A line that also names another of
/// the names without defining it is still a call.
fn calling_lines(text: &str, seam: bool, updater: bool) -> Vec<String> {
    // `::sweep(` and `::sweep;`, not `sweep(`: the check's helper
    // `may_sweep(` is not a caller, and a path to the update's sweep names
    // it after `::`, called or imported. The CoreML cache's own
    // `sweep_siblings` is another function, pinned by its tests to remove
    // only entries under `coreml/`, and is not matched.
    // The crate's own `install` module (ADR-0019) is why the sequence is
    // matched as `updater::install`, not `install::`.
    const NAMES: [&str; 40] = [
        "download::",
        "Opened",
        "make_private_dir",
        "create_private_file",
        "check_private_dir",
        "Wanted",
        "conditions::",
        "install_place",
        "user_may_write",
        "same_volume",
        "in_applications",
        "update_dir(",
        "update_dir::",
        "::sweep(",
        "::sweep;",
        "update_file_rule",
        "unpack_update",
        "RunTool",
        "SystemTools",
        "remove_tree",
        "check_update_bundle_at",
        "check_update_bundle",
        "BundleRefusal",
        "UpdateExpected",
        "CheckSignature",
        "system_version",
        "swap_update_bundle",
        "Swapped",
        "update_swap::",
        "SystemRename",
        "create_new_dir",
        "update_environment",
        "updater::install",
        "unpack_update_at",
        "discard_unpacked",
        "file_matches",
        "PutBackFor",
        "InPlaceRefusal",
        "Unmoved",
        "UnpackError",
    ];
    let lines: Vec<&str> = text.lines().collect();
    let mut found = Vec::new();
    let mut in_block = false;
    for (at, line) in lines.iter().enumerate() {
        let trimmed = line.trim();
        let test_module = *line == "#[cfg(test)]"
            && lines
                .get(at + 1)
                .is_some_and(|next| next.trim() == "mod tests {");
        if test_module {
            break;
        }
        if trimmed.starts_with("//") {
            continue;
        }
        if seam && in_block {
            in_block = trimmed != "}";
            continue;
        }
        if seam && (trimmed.contains("trait GetBody") || trimmed.contains("struct Opened")) {
            in_block = true;
            continue;
        }
        if seam && (trimmed.contains("mod download;") || SEAM_LINES.contains(&trimmed)) {
            continue;
        }
        let opens = updater && trimmed.contains(".open(");
        let calls = |name: &&str| {
            let defines = format!("fn {}(", name.trim_end_matches('('));
            trimmed.contains(*name) && !trimmed.contains(&defines)
        };
        if opens || NAMES.iter().any(calls) {
            found.push(trimmed.to_owned());
        }
    }
    found
}

#[test]
fn wrong_file_is_true_for_length_too_long_and_hash_only() {
    use DownloadError as E;
    let all = [
        (E::Fetch(FailureKind::Connect), false),
        (E::Fetch(FailureKind::Timeout), false),
        (E::Fetch(FailureKind::Status), false),
        (E::Fetch(FailureKind::Redirect), false),
        (E::Length, true),
        (E::TooLong, true),
        (E::Short, false),
        (E::Hash, true),
        (E::Directory, false),
        (E::Wanted, false),
        (E::File, false),
        (E::Stopped, false),
    ];
    for (error, wrong) in all {
        assert_eq!(error.wrong_file(), wrong, "{error:?}");
        // A caller's bug is refused too: the signed values will not change
        // in this run.
        assert_eq!(
            error.refuses_file(),
            wrong || error == E::Wanted,
            "{error:?}"
        );
    }
}

#[test]
fn every_error_after_the_check_leaves_no_file_of_this_call() {
    let bytes = body(1000);
    let signed_right = signed(&bytes);
    let mut other = bytes.clone();
    other[500] ^= 1;
    let signed_wrong = signed(&other);
    let half = || Step::Bytes(bytes[..500].to_vec());
    let cases: Vec<(&str, &Signed, Reply, DownloadError)> = vec![
        (
            "too-long",
            &signed_right,
            ok(None, chunks(&[bytes.as_slice(), &[0]].concat(), 300)),
            DownloadError::TooLong,
        ),
        (
            "short",
            &signed_right,
            ok(None, vec![half()]),
            DownloadError::Short,
        ),
        ("hash", &signed_wrong, served(&bytes), DownloadError::Hash),
        (
            "deadline",
            &signed_right,
            ok(Some(1000), vec![half(), Step::Advance(BUDGET), half()]),
            DownloadError::Fetch(FailureKind::Timeout),
        ),
        (
            "timed-out",
            &signed_right,
            ok(
                Some(1000),
                vec![half(), Step::Fail(io::ErrorKind::TimedOut)],
            ),
            DownloadError::Fetch(FailureKind::Timeout),
        ),
        (
            "broken",
            &signed_right,
            ok(
                Some(1000),
                vec![half(), Step::Fail(io::ErrorKind::ConnectionReset)],
            ),
            DownloadError::Fetch(FailureKind::Connect),
        ),
    ];
    for (name, signed, reply, error) in cases {
        let fixture = Fixture::new(&format!("after-check-{name}"));
        let result = fixture.run(&wanted(NAME, signed), vec![reply]);
        assert_eq!(result, Err(error), "{name}");
        assert!(fixture.entries().is_empty(), "{name}");
    }
}

#[cfg(unix)]
#[test]
fn a_directory_open_to_others_is_directory_and_writes_no_byte() {
    use std::os::unix::fs::PermissionsExt as _;
    let fixture = Fixture::new("open-dir");
    crate::platform::make_private_dir(&fixture.dir).unwrap();
    fs::set_permissions(&fixture.dir, fs::Permissions::from_mode(0o755)).unwrap();
    let bytes = body(1000);
    let signed = signed(&bytes);
    let result = fixture.run(&wanted(NAME, &signed), vec![served(&bytes)]);
    assert_eq!(result, Err(DownloadError::Directory));
    assert!(!fixture.target().exists());
    if let Ok(metadata) = fs::metadata(fixture.part()) {
        assert_eq!(metadata.len(), 0);
    }
}

#[test]
fn a_file_where_the_directory_should_be_is_a_file_error() {
    let fixture = Fixture::new("file-for-dir");
    fs::create_dir(fixture.dir.parent().unwrap()).unwrap();
    fs::write(&fixture.dir, b"").unwrap();
    let bytes = body(10);
    let signed = signed(&bytes);
    let result = fixture.run(&wanted(NAME, &signed), vec![served(&bytes)]);
    assert_eq!(result, Err(DownloadError::File));
    assert_eq!(fs::read(&fixture.dir).unwrap(), b"");
}

/// A scratch file holding `bytes`, in a directory the returned `Scratch` removes.
fn file_holding(name: &str, bytes: &[u8]) -> (Scratch, PathBuf) {
    let scratch = Scratch::new(&format!("matches-{name}"));
    fs::create_dir_all(scratch.dir()).unwrap();
    let path = scratch.dir().join(NAME);
    fs::write(&path, bytes).unwrap();
    (scratch, path)
}

#[test]
fn a_file_with_the_signed_hash_matches() {
    let bytes = body(1000);
    let (_scratch, path) = file_holding("same", &bytes);
    assert!(file_matches(&path, &signed(&bytes).sha256).unwrap());
}

#[test]
fn a_file_with_one_byte_changed_does_not_match() {
    let mut bytes = body(1000);
    let sha256 = signed(&bytes).sha256;
    bytes[500] ^= 1;
    let (_scratch, path) = file_holding("changed", &bytes);
    assert!(!file_matches(&path, &sha256).unwrap());
}

#[test]
fn an_upper_case_hash_does_not_match() {
    let bytes = body(1000);
    let (_scratch, path) = file_holding("upper", &bytes);
    let upper = signed(&bytes).sha256.to_uppercase();
    assert!(!file_matches(&path, &upper).unwrap());
}

#[test]
fn a_missing_file_is_an_error() {
    let scratch = Scratch::new("matches-missing");
    let path = scratch.dir().join(NAME);
    assert!(file_matches(&path, &signed(b"").sha256).is_err());
}

/// Three read pieces of 64 KiB and five bytes more: a hash of the first
/// piece only, or of a piece read twice, would differ.
#[test]
fn a_file_larger_than_one_read_piece_matches_only_its_whole_hash() {
    let bytes = body(3 * 64 * 1024 + 5);
    let (_scratch, path) = file_holding("large", &bytes);
    assert!(file_matches(&path, &signed(&bytes).sha256).unwrap());
    let first = signed(&bytes[..64 * 1024]).sha256;
    assert!(!file_matches(&path, &first).unwrap());
}

/// The second hash reads through the handle Garim holds, from its start
/// wherever the handle stands, and the whole file each time.
#[test]
fn an_open_file_is_hashed_from_its_start() {
    let bytes = body(2 * 64 * 1024 + 3);
    let (_scratch, path) = file_holding("open", &bytes);
    let mut file = fs::File::open(&path).unwrap();
    let mut first = [0u8; 10];
    file.read_exact(&mut first).unwrap();
    let sha256 = signed(&bytes).sha256;
    assert!(open_file_matches(&mut file, &sha256).unwrap());
    assert!(open_file_matches(&mut file, &sha256).unwrap());
    let mut changed = bytes.clone();
    changed[70_000] ^= 1;
    fs::write(&path, &changed).unwrap();
    assert!(!open_file_matches(&mut file, &sha256).unwrap());
}

// The Setup thread's job: every system call comes in as a parameter.

/// A downloaded Setup's record for `bytes`, as the download left it.
fn setup_record(bytes: &[u8]) -> crate::updater::UpdateFile {
    let signed = signed(bytes);
    crate::updater::UpdateFile {
        version: Version::parse("0.2.0").unwrap(),
        name: "Garim-0.2.0-windows-x64-setup.exe".to_owned(),
        size: signed.size,
        sha256: signed.sha256,
        target: Target::WindowsX64,
    }
}

/// What the fake start was given and how its Setup ends.
struct FakeStart {
    started: Cell<usize>,
    answer: io::Result<Option<i32>>,
    start_fails: bool,
}

impl FakeStart {
    fn new(code: Option<i32>) -> FakeStart {
        FakeStart {
            started: Cell::new(0),
            answer: Ok(code),
            start_fails: false,
        }
    }

    fn start(&self, _held: &fs::File, _path: &Path) -> io::Result<SetupWait> {
        self.started.set(self.started.get() + 1);
        if self.start_fails {
            return Err(io::Error::other("no start"));
        }
        let answer = match &self.answer {
            Ok(code) => Ok(*code),
            Err(error) => Err(io::Error::new(error.kind(), "wait")),
        };
        Ok(Box::new(move || answer))
    }
}

fn run_setup(
    path: &Path,
    file: &crate::updater::UpdateFile,
    fake: &FakeStart,
    stop: &Stop,
) -> Option<SetupEnded> {
    setup_job(
        path,
        file,
        &crate::platform::open_held,
        &|held, path| fake.start(held, path),
        stop,
    )
}

#[test]
fn the_setup_job_starts_setup_on_a_matching_file_and_reports_its_exit() {
    let bytes = body(1000);
    let (_scratch, path) = file_holding("setup-good", &bytes);
    for code in [Some(0), Some(7), None] {
        let fake = FakeStart::new(code);
        let ended = run_setup(&path, &setup_record(&bytes), &fake, &Stop::new());
        assert_eq!(ended, Some(SetupEnded::Exited(code)), "{code:?}");
        assert_eq!(fake.started.get(), 1);
        assert!(path.exists());
    }
}

#[test]
fn a_changed_file_is_removed_and_reported_changed_without_a_start() {
    let bytes = body(1000);
    let record = setup_record(&bytes);
    let mut other = bytes.clone();
    other[10] ^= 1;
    let (_scratch, path) = file_holding("setup-changed", &other);
    let fake = FakeStart::new(Some(0));
    assert_eq!(
        run_setup(&path, &record, &fake, &Stop::new()),
        Some(SetupEnded::Changed)
    );
    assert_eq!(fake.started.get(), 0);
    assert!(!path.exists());
}

/// A busy file (another program has it open: a sharing violation) is a
/// start that failed: the file is kept, so a press may try again.
#[test]
fn a_busy_file_starts_nothing_and_is_kept() {
    let bytes = body(1000);
    let (_scratch, path) = file_holding("setup-busy", &bytes);
    let fake = FakeStart::new(Some(0));
    let ended = setup_job(
        &path,
        &setup_record(&bytes),
        &|_| Err(OpenHeld::Busy),
        &|held, path| fake.start(held, path),
        &Stop::new(),
    );
    assert_eq!(ended, Some(SetupEnded::StartFailed));
    assert_eq!(fake.started.get(), 0);
    assert!(path.exists());
}

/// An open refused for a reason that a later press would meet again
/// (access denied, a scanner that blocks the file for good) is not a
/// busy file: the file is removed if it can be and the answer is
/// `Changed`, so no press answers "not installed" for ever.
#[test]
fn an_open_refused_for_good_is_changed() {
    let bytes = body(1000);
    let (_scratch, path) = file_holding("setup-refused", &bytes);
    let fake = FakeStart::new(Some(0));
    let ended = setup_job(
        &path,
        &setup_record(&bytes),
        &|_| Err(OpenHeld::Other),
        &|held, path| fake.start(held, path),
        &Stop::new(),
    );
    assert_eq!(ended, Some(SetupEnded::Changed));
    assert_eq!(fake.started.get(), 0);
    assert!(!path.exists());
}

#[test]
fn a_file_that_is_gone_is_changed() {
    let scratch = Scratch::new("setup-missing");
    let path = scratch.dir().join("Garim-0.2.0-windows-x64-setup.exe");
    let fake = FakeStart::new(Some(0));
    let ended = setup_job(
        &path,
        &setup_record(b"x"),
        &|_| Err(OpenHeld::Gone),
        &|held, path| fake.start(held, path),
        &Stop::new(),
    );
    assert_eq!(ended, Some(SetupEnded::Changed));
    assert_eq!(fake.started.get(), 0);
}

/// Setup is started while the stop's lock is held, so a stop that returned
/// has seen the start made or kept it from being made.
#[test]
fn the_setup_job_starts_setup_inside_the_stops_lock() {
    let bytes = body(1000);
    let (_scratch, path) = file_holding("setup-locked", &bytes);
    let stop = Stop::new();
    let held = Cell::new(None);
    let start = |_: &fs::File, _: &Path| -> io::Result<SetupWait> {
        held.set(Some(stop.held_now()));
        Ok(Box::new(|| Ok(Some(0))))
    };
    let ended = setup_job(
        &path,
        &setup_record(&bytes),
        &crate::platform::open_held,
        &start,
        &stop,
    );
    assert_eq!(ended, Some(SetupEnded::Exited(Some(0))));
    assert_eq!(held.get(), Some(true));
    assert!(!stop.held_now());
}

/// Once the stop is set nothing is started, removed or reported: the
/// window is quitting.
#[test]
fn a_stopped_job_starts_nothing_and_reports_nothing() {
    let bytes = body(1000);
    let (_scratch, path) = file_holding("setup-stopped", &bytes);
    let stop = Stop::new();
    stop.stop();
    let fake = FakeStart::new(Some(0));
    assert_eq!(run_setup(&path, &setup_record(&bytes), &fake, &stop), None);
    assert_eq!(fake.started.get(), 0);
    let mut other = bytes.clone();
    other[0] ^= 1;
    let (_other_scratch, changed) = file_holding("setup-stopped-changed", &other);
    assert_eq!(
        run_setup(&changed, &setup_record(&bytes), &fake, &stop),
        None
    );
    assert!(changed.exists(), "a stopped job removes nothing");
}

#[test]
fn a_start_that_fails_reports_start_failed_and_a_failed_wait_no_code() {
    let bytes = body(1000);
    let (_scratch, path) = file_holding("setup-start-fails", &bytes);
    let fails = FakeStart {
        start_fails: true,
        ..FakeStart::new(Some(0))
    };
    let ended = run_setup(&path, &setup_record(&bytes), &fails, &Stop::new());
    assert_eq!(ended, Some(SetupEnded::StartFailed));
    let wait_fails = FakeStart {
        answer: Err(io::Error::other("wait")),
        ..FakeStart::new(None)
    };
    let ended = run_setup(&path, &setup_record(&bytes), &wait_fails, &Stop::new());
    assert_eq!(ended, Some(SetupEnded::Exited(None)));
}
