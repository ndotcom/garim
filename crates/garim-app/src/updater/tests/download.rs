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
use crate::updater::download::{DownloadError, Wanted, download};
use crate::updater::manifest::MAX_PAYLOAD;
use crate::updater::{FailureKind, GetBody, Opened, Version};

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
        let mut script = Script {
            replies: replies.into(),
            asked: Rc::clone(&self.asked),
            clock: Rc::clone(&self.clock),
        };
        let clock = Rc::clone(&self.clock);
        download(
            &self.dir,
            wanted,
            &mut script,
            self.start + BUDGET,
            &move || clock.get(),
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
    Wanted {
        version: Version::parse("0.1.1").unwrap(),
        file,
        size: signed.size,
        sha256: &signed.sha256,
    }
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
    let part = fixture.part();
    let steps = vec![
        Step::Bytes(bytes.clone()),
        Step::Check(Box::new(move || {
            assert_eq!(fs::metadata(&part).unwrap().len(), 1000);
        })),
        Step::Bytes(vec![0]),
        Step::Check(Box::new(|| panic!("read on after the byte past the size"))),
    ];
    let result = fixture.run(&wanted(NAME, &signed), vec![ok(Some(1000), steps)]);
    assert_eq!(result, Err(DownloadError::TooLong));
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
    ];
    for (error, wrong) in all {
        assert_eq!(error.wrong_file(), wrong, "{error:?}");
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
