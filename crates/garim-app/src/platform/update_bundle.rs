// SPDX-License-Identifier: GPL-3.0-or-later
//! The checks on an unpacked or installed update bundle (ADR-0029, section
//! 3 (b)): whether the bundle at a path may become the installed Garim.

use std::ffi::OsStr;
use std::fs::File;
use std::io::Read;
use std::path::Path;

use super::self_check::{CheckError, TEAM_KEY, requirement};
use super::update_unpack::RunTool;
use crate::updater::{SelfVerdict, Team, Version};

/// What an update bundle must match: the developer team held since the
/// check at start, and the release's version.
pub(crate) struct UpdateExpected<'a> {
    version: &'a Version,
    team: &'a Team,
}

impl<'a> UpdateExpected<'a> {
    /// From the verdict of the check at start (the team held in memory
    /// since then, ADR-0029) and the release's version from the verified
    /// manifest; `None` unless the verdict is [`SelfVerdict::Passed`].
    /// That the team comes from the check at start is the caller's
    /// convention, not a guarantee: a verdict can be built from any team.
    pub(crate) fn held(start: &'a SelfVerdict, version: &'a Version) -> Option<UpdateExpected<'a>> {
        match start {
            SelfVerdict::Passed { team } => Some(UpdateExpected { version, team }),
            SelfVerdict::Pending | SelfVerdict::Off(_) => None,
        }
    }
}

/// Why a bundle is refused. Carries no value read from the bundle and no
/// path: its `Debug` text is the kind's name, safe to log.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BundleRefusal {
    /// The path is not absolute; nothing was run or read.
    Place,
    /// The signature check failed, or the requirement could not be parsed.
    Signature,
    /// `plutil` could not be started, or gave anything but one string in
    /// the exact form.
    Unreadable,
    /// The bundle's team entry is not the held team.
    Team,
    /// The bundle's version is not the release's.
    Version,
    /// The bundle's minimum system is not a version, or is newer than the
    /// running system.
    MinimumSystem,
    /// The executable's name is not Garim's, the file cannot be read, or
    /// the system would not run it as this process's architecture.
    Architecture,
}

/// The signature check of a bundle path against a requirement's text:
/// `macos::check_bundle_at` in the product, scripted in tests.
pub(super) type CheckSignature<'a> = &'a dyn Fn(&Path, &str) -> Result<(), CheckError>;

/// Whether `app` may become the installed Garim, checked in this order
/// and stopping at the first refusal (ADR-0029, section 3 (b)):
///
/// 1. `app` is absolute, else [`BundleRefusal::Place`] before anything runs.
/// 2. `signature` with the release's requirement for the HELD team; any
///    error is [`BundleRefusal::Signature`]. Nothing is read before it
///    passed: what follows is read from a bundle whose seal has just been
///    checked (its `Info.plist` is bound by the signature, and the
///    executable is the one that plist names), and a string from an
///    unsealed file decides nothing.
/// 3. Four strings of `Contents/Info.plist`, each by [`plist_string`]
///    ([`BundleRefusal::Unreadable`] when one is not a string in the exact
///    form), read and judged one at a time: the team entry equals the held
///    team ([`BundleRefusal::Team`]); `CFBundleShortVersionString` equals
///    the release's version ([`BundleRefusal::Version`]; the release pins
///    it equal to `CFBundleVersion`); `LSMinimumSystemVersion` is no newer
///    than `system` ([`BundleRefusal::MinimumSystem`]);
///    `CFBundleExecutable` is exactly `Garim`.
/// 4. The first 28 bytes of `Contents/MacOS/Garim` pass [`runs_here`] for
///    `wanted`; a wrong name, a missing or short file, or a header that
///    fails is [`BundleRefusal::Architecture`]. No path is built from a
///    string of the bundle.
///
/// Writes and removes nothing, logs nothing; it blocks while the tools
/// and the signature check run.
pub(super) fn check_update_bundle(
    app: &Path,
    expected: &UpdateExpected<'_>,
    (system, wanted): ([u32; 3], Wanted),
    tools: &mut dyn RunTool,
    signature: CheckSignature<'_>,
) -> Result<(), BundleRefusal> {
    if !app.is_absolute() {
        return Err(BundleRefusal::Place);
    }
    signature(app, &requirement(expected.team)).map_err(|_| BundleRefusal::Signature)?;
    let contents = app.join("Contents");
    let plist = contents.join("Info.plist");
    let mut read = |key| plist_string(tools, &plist, key).ok_or(BundleRefusal::Unreadable);
    let team = read(TEAM_KEY)?;
    refuse_unless(
        Team::parse(&team).as_ref() == Some(expected.team),
        BundleRefusal::Team,
    )?;
    let version = read("CFBundleShortVersionString")?;
    let same_version = Version::parse(&version).as_ref() == Some(expected.version);
    refuse_unless(same_version, BundleRefusal::Version)?;
    let minimum = read("LSMinimumSystemVersion")?;
    let runs_on = minimum_system(&minimum).is_some_and(|minimum| minimum <= system);
    refuse_unless(runs_on, BundleRefusal::MinimumSystem)?;
    let executable = read("CFBundleExecutable")?;
    refuse_unless(executable == "Garim", BundleRefusal::Architecture)?;
    let file = File::open(contents.join("MacOS").join("Garim"));
    let runs = file.is_ok_and(|file| runs_here(file, wanted));
    refuse_unless(runs, BundleRefusal::Architecture)
}

/// `Ok` when `holds`, else `Err(refusal)`.
fn refuse_unless(holds: bool, refusal: BundleRefusal) -> Result<(), BundleRefusal> {
    if holds { Ok(()) } else { Err(refusal) }
}

/// A minimum system in the release checker's grammar
/// (`platform/macos/scripts/check-bundle.sh`:
/// `^(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){1,2}$`), each field a `u32`, a
/// missing third field 0; `None` for anything else. Arrays compare field
/// by field, as versions do.
fn minimum_system(text: &str) -> Option<[u32; 3]> {
    let mut fields = [0; 3];
    let mut count = 0;
    for part in text.split('.') {
        let digits = !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
        let leading_zero = part.len() > 1 && part.starts_with('0');
        if !digits || leading_zero {
            return None;
        }
        *fields.get_mut(count)? = part.parse().ok()?;
        count += 1;
    }
    (count >= 2).then_some(fields)
}

/// The CPU type and the whole subtype words a thin executable may carry to
/// run as this process's architecture. Built only by [`running`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Wanted {
    cpu: u32,
    subtypes: &'static [u32],
}

/// The [`Wanted`] pair for a process built for `arch` (the spelling of
/// `std::env::consts::ARCH`); `None` for any architecture Garim does not
/// build for on macOS.
///
/// The subtypes are whole words, with no mask: the kernel grades a
/// subtype's top byte apart as "features" (`bsd/kern/kern_exec.c`
/// l.1463-1464) by a rule not read here, so only words seen on files this
/// system runs are taken (arm64: `0`; x86_64: `3` and `CPU_SUBTYPE_LIB64 |
/// 3`, `mach/machine.h`).
pub(super) fn running(arch: &str) -> Option<Wanted> {
    match arch {
        "aarch64" => Some(Wanted {
            cpu: 0x0100_000c,
            subtypes: &[0],
        }),
        "x86_64" => Some(Wanted {
            cpu: 0x0100_0007,
            subtypes: &[3, 0x8000_0003],
        }),
        _ => None,
    }
}

/// The bytes of a `mach_header_64` up to and with its flags word
/// (`mach-o/loader.h` l.73-93).
const HEADER: usize = 28;

/// Whether the first 28 bytes `executable` gives pass [`thin`] for
/// `wanted`. Reads no byte past the 28th (`take`), so the caller may hand
/// it the opened file itself; fewer bytes, or a read error, is `false`.
fn runs_here(executable: impl Read, wanted: Wanted) -> bool {
    let mut header = Vec::with_capacity(HEADER);
    let limit = HEADER as u64;
    if executable.take(limit).read_to_end(&mut header).is_err() {
        return false;
    }
    <[u8; HEADER]>::try_from(header.as_slice()).is_ok_and(|header| thin(&header, wanted))
}

/// `MH_MAGIC_64` as a little-endian word: the file begins `cf fa ed fe`.
const MH_MAGIC_64: u32 = 0xfeed_facf;
/// `MH_EXECUTE`.
const MH_EXECUTE: u32 = 2;
/// `MH_DYLDLINK | MH_PIE` (`mach-o/loader.h` l.131, l.190).
const LINKED_AND_POSITION_INDEPENDENT: u32 = 0x0020_0004;

/// Whether `header` is a THIN, dynamically linked, position-independent
/// executable for `wanted`, every word little-endian. Anything else is
/// refused, a universal file whatever it holds: for one the kernel takes
/// the best-graded slice of the whole CPU family
/// (`bsd/kern/mach_fat.c` l.99-123), so judging one slice is not the
/// kernel's judgement, while a thin file leaves it no choice to differ on.
/// The kernel refuses an executable without `MH_DYLDLINK` and requires
/// `MH_PIE` by its own rule (`bsd/kern/mach_loader.c` l.858-875); both are
/// always required here, which is stricter.
fn thin(header: &[u8; HEADER], wanted: Wanted) -> bool {
    let word = |at: usize| {
        u32::from_le_bytes([header[at], header[at + 1], header[at + 2], header[at + 3]])
    };
    let flags = word(24);
    word(0) == MH_MAGIC_64
        && word(4) == wanted.cpu
        && wanted.subtypes.contains(&word(8))
        && word(12) == MH_EXECUTE
        && flags & LINKED_AND_POSITION_INDEPENDENT == LINKED_AND_POSITION_INDEPENDENT
}

/// The tool that reads one value of a property list.
const PLUTIL: &str = "/usr/bin/plutil";

/// What `plutil … xml1` prints before a string's value: the first three
/// of its five lines and the fourth line's opening tag.
const BEFORE_VALUE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
    <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
    <plist version=\"1.0\">\n\
    <string>";

/// What it prints after the value.
const AFTER_VALUE: &str = "</string>\n</plist>\n";

/// The string under `key` in the property list `plist` (an absolute path),
/// by `plutil -extract <key> xml1 -o - <plist>`, the form the release
/// scripts read the team entry with.
///
/// A tool is run because ADR-0029 allows a `plutil` spawn only where no
/// safe reader exists in a crate it names, and none does: the property-list
/// parser of `core-foundation` hands back a raw owned pointer that needs
/// `unsafe` to wrap, and the Foundation readers of `objc2-foundation`
/// (`NSDictionary::dictionaryWithContentsOfURL`,
/// `NSPropertyListSerialization`) are `unsafe fn`. A bundle object
/// (`CFBundle`, `NSBundle`) is no way round it: it is cached per path, so
/// after the swap one for the installed path could give the old bundle's
/// values.
///
/// Accepted only when the tool ended with status 0,
/// wrote nothing to its error stream, and printed exactly the five lines of
/// a string whose value is not empty and holds no `<`, no `&` and no
/// control character: so no XML is decoded, and another type, a value over
/// two lines or an entity has another form and is `None`. A tool that
/// cannot be started is `None` too. The tool's output is compared here and
/// dropped; it holds the plist's path on failure and is never logged.
fn plist_string(tools: &mut dyn RunTool, plist: &Path, key: &str) -> Option<String> {
    let args = [
        OsStr::new("-extract"),
        OsStr::new(key),
        OsStr::new("xml1"),
        OsStr::new("-o"),
        OsStr::new("-"),
        plist.as_os_str(),
    ];
    let output = tools.run(Path::new(PLUTIL), &args).ok()?;
    if output.status != Some(0) || !output.stderr.is_empty() {
        return None;
    }
    let printed = std::str::from_utf8(&output.stdout).ok()?;
    let value = printed
        .strip_prefix(BEFORE_VALUE)?
        .strip_suffix(AFTER_VALUE)?;
    let plain = !value.is_empty()
        && !value
            .chars()
            .any(|c| c == '<' || c == '&' || c.is_control());
    plain.then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::io;
    use std::path::PathBuf;

    use super::*;
    use crate::instance::tests::Scratch;
    use crate::platform::update_unpack::ToolOutput;

    /// What a scripted run of a tool answers.
    #[derive(Clone)]
    enum Reply {
        /// Ended with this status (`None`: by a signal), output and error
        /// output.
        Exit(Option<i32>, Vec<u8>, Vec<u8>),
        /// Could not be started.
        NotStarted,
    }

    /// A runner that records every run and answers from a script; a run
    /// past the script is answered as not started.
    struct Script {
        runs: Vec<(PathBuf, Vec<OsString>)>,
        replies: VecDeque<Reply>,
    }

    fn script(replies: &[Reply]) -> Script {
        Script {
            runs: Vec::new(),
            replies: replies.iter().cloned().collect(),
        }
    }

    impl RunTool for Script {
        fn run(&mut self, program: &Path, args: &[&OsStr]) -> io::Result<ToolOutput> {
            let args = args.iter().map(|arg| arg.to_os_string()).collect();
            self.runs.push((program.to_path_buf(), args));
            match self.replies.pop_front() {
                Some(Reply::Exit(status, stdout, stderr)) => Ok(ToolOutput {
                    status,
                    stdout,
                    stderr,
                }),
                Some(Reply::NotStarted) | None => Err(io::ErrorKind::NotFound.into()),
            }
        }
    }

    const HEAD: &[u8] = b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
        <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
        <plist version=\"1.0\">\n";

    /// `plutil`'s output for a value whose fourth line is `line`.
    fn printed(line: &[u8]) -> Vec<u8> {
        let mut out = HEAD.to_vec();
        out.extend_from_slice(line);
        out.extend_from_slice(b"\n</plist>\n");
        out
    }

    /// `plutil`'s output for the string `value`.
    fn string(value: &str) -> Vec<u8> {
        printed(format!("<string>{value}</string>").as_bytes())
    }

    /// A clean run that printed `stdout`.
    fn ok(stdout: Vec<u8>) -> Reply {
        Reply::Exit(Some(0), stdout, Vec::new())
    }

    /// A plist path under a scratch directory; scripted runs never read it.
    fn scripted_plist(name: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new(name);
        let plist = scratch.dir().join("Info.plist");
        (scratch, plist)
    }

    #[test]
    fn a_string_is_accepted_only_in_the_exact_five_lines() {
        let (_scratch, plist) = scripted_plist("five-lines");
        let mut tools = script(&[ok(string("ABCDE12345"))]);
        let read = plist_string(&mut tools, &plist, "GarimDeveloperTeam");
        assert_eq!(read.as_deref(), Some("ABCDE12345"));
        let crlf = String::from_utf8(string("x"))
            .unwrap()
            .replace('\n', "\r\n");
        let unfinished = string("x")[..string("x").len() - 1].to_vec();
        let doctype = String::from_utf8(string("x"))
            .unwrap()
            .replace("PLIST 1.0", "PLIST 1.1");
        let four = String::from_utf8(string("x"))
            .unwrap()
            .replace("<plist version=\"1.0\">\n", "");
        let refused = [
            Reply::Exit(Some(1), string("x"), Vec::new()),
            Reply::Exit(Some(0), string("x"), b"warning".to_vec()),
            Reply::Exit(None, string("x"), Vec::new()),
            ok(Vec::new()),
            ok(four.into_bytes()),
            ok(string("a\nb")),
            ok(printed(b"<integer>14</integer>")),
            ok(printed(b"<array/>")),
            ok(printed(b"<dict/>")),
            ok(printed(b"<true/>")),
            ok(printed(b"<data>AA==</data>")),
            ok(printed(b"<date>2026-01-01T00:00:00Z</date>")),
            ok(string("a&amp;b")),
            ok(string("a<b")),
            ok(string("")),
            ok(string("a\tb")),
            ok(crlf.into_bytes()),
            ok(unfinished),
            ok(doctype.into_bytes()),
            ok(printed(b"<string>\xff</string>")),
            Reply::NotStarted,
            ok([string("x"), b"x".to_vec()].concat()),
            ok([b"\xef\xbb\xbf".to_vec(), string("x")].concat()),
            ok(string("a\u{7f}b")),
            ok(string("a\u{85}b")),
        ];
        for (at, reply) in refused.into_iter().enumerate() {
            let mut tools = script(&[reply]);
            let read = plist_string(&mut tools, &plist, "GarimDeveloperTeam");
            assert_eq!(read, None, "case {at}");
        }
    }

    const MH_MAGIC_64: u32 = 0xfeed_facf;
    const ARM64: u32 = 0x0100_000c;
    const X86_64: u32 = 0x0100_0007;
    const EXECUTE: u32 = 2;
    /// `MH_DYLDLINK | MH_PIE`.
    const LINKED_PIE: u32 = 0x0020_0004;

    fn arm64() -> Wanted {
        running("aarch64").unwrap()
    }

    fn x86_64() -> Wanted {
        running("x86_64").unwrap()
    }

    /// A 28-byte Mach-O header, every word little-endian.
    fn header(magic: u32, cpu: u32, subtype: u32, filetype: u32, flags: u32) -> [u8; 28] {
        let mut out = [0_u8; 28];
        for (at, word) in [
            (0, magic),
            (4, cpu),
            (8, subtype),
            (12, filetype),
            (24, flags),
        ] {
            out[at..at + 4].copy_from_slice(&word.to_le_bytes());
        }
        out
    }

    /// A sound arm64 executable's header.
    fn sound_arm64() -> [u8; 28] {
        header(MH_MAGIC_64, ARM64, 0, EXECUTE, LINKED_PIE)
    }

    #[test]
    fn running_knows_the_two_architectures_and_refuses_any_other() {
        let arm = running("aarch64").unwrap();
        assert_eq!((arm.cpu, arm.subtypes), (ARM64, &[0][..]));
        let intel = running("x86_64").unwrap();
        assert_eq!((intel.cpu, intel.subtypes), (X86_64, &[3, 0x8000_0003][..]));
        assert_eq!(running("riscv64"), None);
        assert_eq!(running(""), None);
    }

    #[test]
    fn a_thin_executable_for_the_wanted_architecture_passes() {
        assert!(thin(&sound_arm64(), arm64()));
        assert!(runs_here(&sound_arm64()[..], arm64()));
        // A real executable's flags hold more bits than the two required
        // (the installed Garim's word).
        let real_flags = header(MH_MAGIC_64, ARM64, 0, EXECUTE, 0x00a0_0085);
        assert!(thin(&real_flags, arm64()));
        for subtype in [3, 0x8000_0003] {
            let intel = header(MH_MAGIC_64, X86_64, subtype, EXECUTE, LINKED_PIE);
            assert!(thin(&intel, x86_64()), "{subtype:#x}");
        }
    }

    #[test]
    fn a_thin_file_that_is_not_an_executable_is_refused() {
        for filetype in [6, 0] {
            let other = header(MH_MAGIC_64, ARM64, 0, filetype, LINKED_PIE);
            assert!(!thin(&other, arm64()), "{filetype}");
        }
    }

    #[test]
    fn an_executable_that_is_not_dynamically_linked_or_not_position_independent_is_refused() {
        for flags in [0x0020_0000, 0x0000_0004, 0] {
            let other = header(MH_MAGIC_64, ARM64, 0, EXECUTE, flags);
            assert!(!thin(&other, arm64()), "{flags:#x}");
        }
    }

    #[test]
    fn a_32_bit_or_big_endian_thin_file_is_refused() {
        // `ce fa ed fe` and `fe ed fa cf` as the file's first bytes.
        for magic in [0xfeed_face, 0xcffa_edfe] {
            let other = header(magic, ARM64, 0, EXECUTE, LINKED_PIE);
            assert!(!thin(&other, arm64()), "{magic:#x}");
        }
    }

    /// A universal file's header and table, big-endian as the format has
    /// it, `(cpu, subtype)` per entry, padded with zeros past 28 bytes.
    fn universal(magic: [u8; 4], entries: &[(u32, u32)]) -> Vec<u8> {
        let mut out = magic.to_vec();
        out.extend_from_slice(&u32::try_from(entries.len()).unwrap().to_be_bytes());
        for (at, (cpu, subtype)) in entries.iter().enumerate() {
            let offset = 0x4000 * (u32::try_from(at).unwrap() + 1);
            for word in [*cpu, *subtype, offset, 0x1000, 14] {
                out.extend_from_slice(&word.to_be_bytes());
            }
        }
        out.extend_from_slice(&[0; 64]);
        out
    }

    #[test]
    fn a_universal_file_is_refused_whatever_it_holds() {
        let arm64e = (ARM64, 0x8000_0002);
        let cases = [
            universal([0xca, 0xfe, 0xba, 0xbe], &[(ARM64, 0)]),
            universal([0xca, 0xfe, 0xba, 0xbe], &[(ARM64, 0), arm64e]),
            universal([0xca, 0xfe, 0xba, 0xbf], &[(ARM64, 0)]),
            universal([0xbe, 0xba, 0xfe, 0xca], &[(ARM64, 0)]),
        ];
        for (at, bytes) in cases.iter().enumerate() {
            assert!(!runs_here(&bytes[..], arm64()), "case {at}");
        }
    }

    #[test]
    fn only_whole_known_subtypes_pass() {
        for subtype in [0x8000_0000, 0x8000_0002, 1, 2, 3, 12] {
            let other = header(MH_MAGIC_64, ARM64, subtype, EXECUTE, LINKED_PIE);
            assert!(!thin(&other, arm64()), "{subtype:#x}");
        }
        for subtype in [8, 0x0100_0003, 0] {
            let other = header(MH_MAGIC_64, X86_64, subtype, EXECUTE, LINKED_PIE);
            assert!(!thin(&other, x86_64()), "{subtype:#x}");
        }
    }

    #[test]
    fn the_other_architecture_is_refused() {
        let intel = header(MH_MAGIC_64, X86_64, 3, EXECUTE, LINKED_PIE);
        assert!(!thin(&intel, arm64()));
        assert!(!thin(&sound_arm64(), x86_64()));
    }

    #[test]
    fn a_java_class_file_a_text_file_and_an_empty_input_are_refused() {
        // A class file begins `ca fe ba be`, then its minor and major
        // version, big-endian (here 0 and 65).
        let mut class = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 65];
        class.extend_from_slice(&[0; 32]);
        let text = b"#!/bin/sh\necho this is a text file and not an executable\n";
        for (at, bytes) in [&class[..], &text[..], &[][..]].into_iter().enumerate() {
            assert!(!runs_here(bytes, arm64()), "case {at}");
        }
    }

    #[test]
    fn fewer_than_twenty_eight_bytes_are_refused() {
        let sound = sound_arm64();
        for length in [0, 4, 16, 27] {
            assert!(!runs_here(&sound[..length], arm64()), "{length}");
        }
    }

    /// A reader over a sound header that panics on a read after its 28
    /// bytes were delivered, and on a read whose buffer would take a 29th.
    struct NoMoreThan28 {
        header: [u8; 28],
        at: usize,
    }

    impl Read for NoMoreThan28 {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            assert!(self.at < 28, "a read after 28 bytes were delivered");
            assert!(
                self.at + buf.len() <= 28,
                "a buffer that would take byte 29"
            );
            let count = buf.len();
            buf.copy_from_slice(&self.header[self.at..self.at + count]);
            self.at += count;
            Ok(count)
        }
    }

    #[test]
    fn no_more_than_twenty_eight_bytes_are_read() {
        let reader = NoMoreThan28 {
            header: sound_arm64(),
            at: 0,
        };
        assert!(runs_here(reader, arm64()));
    }

    /// A made-up team; no test uses a real one.
    const TEAM: &str = "ABCDE12345";
    const VERSION: &str = "1.2.3";
    const SYSTEM: [u32; 3] = [26, 6, 2];

    /// The verdict and version an expectation borrows from.
    struct Held {
        verdict: SelfVerdict,
        version: Version,
    }

    fn held() -> Held {
        Held {
            verdict: SelfVerdict::Passed {
                team: Team::parse(TEAM).unwrap(),
            },
            version: Version::parse(VERSION).unwrap(),
        }
    }

    /// `<scratch>/config/Garim.app` with a sound arm64 header as its
    /// executable; the property list is never written (`plutil` is
    /// scripted).
    fn bundle(name: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new(name);
        let app = scratch.dir().join("Garim.app");
        write_header(&app.join("Contents").join("MacOS").join("Garim"));
        (scratch, app)
    }

    /// Writes a sound arm64 header at `path`, making its directories.
    fn write_header(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, sound_arm64()).unwrap();
    }

    /// The four answers of `plutil`, in the order the keys are read.
    fn answers(team: &str, version: &str, minimum: &str, executable: &str) -> Vec<Reply> {
        [team, version, minimum, executable]
            .map(|value| ok(string(value)))
            .to_vec()
    }

    fn matching() -> Vec<Reply> {
        answers(TEAM, VERSION, "14.0", "Garim")
    }

    const PASS: CheckSignature<'static> = &|_, _| Ok(());

    /// The check of `app` as an arm64 process on [`SYSTEM`], with a
    /// signature check that passes.
    fn check(app: &Path, system: [u32; 3], tools: &mut Script) -> Result<(), BundleRefusal> {
        let held = held();
        let expected = UpdateExpected::held(&held.verdict, &held.version).unwrap();
        check_update_bundle(app, &expected, (system, arm64()), tools, PASS)
    }

    #[test]
    fn a_bundle_that_matches_passes() {
        let (_scratch, app) = bundle("matches");
        let mut tools = script(&matching());
        assert_eq!(check(&app, SYSTEM, &mut tools), Ok(()));
    }

    #[test]
    fn a_relative_path_is_refused_before_anything_runs() {
        let held = held();
        let expected = UpdateExpected::held(&held.verdict, &held.version).unwrap();
        let signed = std::cell::Cell::new(0);
        let signature = |_: &Path, _: &str| {
            signed.set(signed.get() + 1);
            Ok(())
        };
        let mut tools = script(&matching());
        let app = Path::new("Garim.app");
        let refused =
            check_update_bundle(app, &expected, (SYSTEM, arm64()), &mut tools, &signature);
        assert_eq!(refused, Err(BundleRefusal::Place));
        assert_eq!(signed.get(), 0);
        assert!(tools.runs.is_empty());
    }

    #[test]
    fn the_signature_is_checked_first_with_the_held_teams_requirement() {
        let (_scratch, app) = bundle("signature");
        let held = held();
        let expected = UpdateExpected::held(&held.verdict, &held.version).unwrap();
        let wanted = super::super::self_check::requirement(&Team::parse(TEAM).unwrap());
        for error in [
            CheckError::RequirementText,
            CheckError::NotABundle,
            CheckError::Status(-67050),
        ] {
            let seen = std::cell::RefCell::new(Vec::new());
            let signature = |path: &Path, requirement: &str| {
                seen.borrow_mut()
                    .push((path.to_path_buf(), requirement.to_owned()));
                Err(error)
            };
            let mut tools = script(&matching());
            let refused =
                check_update_bundle(&app, &expected, (SYSTEM, arm64()), &mut tools, &signature);
            assert_eq!(refused, Err(BundleRefusal::Signature), "{error:?}");
            assert_eq!(seen.into_inner(), [(app.clone(), wanted.clone())]);
            assert!(tools.runs.is_empty(), "{error:?}");
        }
    }

    #[test]
    fn each_key_is_read_from_the_bundles_own_file_by_plutil() {
        let (_scratch, app) = bundle("keys");
        let mut tools = script(&matching());
        assert_eq!(check(&app, SYSTEM, &mut tools), Ok(()));
        let plist = app.join("Contents").join("Info.plist");
        let keys = [
            "GarimDeveloperTeam",
            "CFBundleShortVersionString",
            "LSMinimumSystemVersion",
            "CFBundleExecutable",
        ];
        let runs: Vec<(PathBuf, Vec<OsString>)> = keys
            .iter()
            .map(|key| {
                let args = ["-extract", key, "xml1", "-o", "-"].map(OsString::from);
                let mut args = args.to_vec();
                args.push(plist.clone().into_os_string());
                (PathBuf::from("/usr/bin/plutil"), args)
            })
            .collect();
        assert_eq!(tools.runs, runs);
    }

    #[test]
    fn another_team_is_refused() {
        let (_scratch, app) = bundle("another-team");
        let mut tools = script(&answers("ZYXWV98765", VERSION, "14.0", "Garim"));
        let refused = check(&app, SYSTEM, &mut tools);
        assert_eq!(refused, Err(BundleRefusal::Team));
        let text = format!("{refused:?}");
        assert!(
            !text.contains(TEAM) && !text.contains("ZYXWV98765"),
            "{text}"
        );
    }

    #[test]
    fn a_team_entry_that_is_not_ten_of_the_alphabet_is_refused() {
        let (_scratch, app) = bundle("bad-team");
        for team in ["abcde12345", "ABCDE1234", "ABCDE123456", "ABCDE-2345"] {
            let mut tools = script(&answers(team, VERSION, "14.0", "Garim"));
            let refused = check(&app, SYSTEM, &mut tools);
            assert_eq!(refused, Err(BundleRefusal::Team), "{team}");
            assert!(!format!("{refused:?}").contains(team), "{team}");
        }
    }

    #[test]
    fn another_version_is_refused() {
        let (_scratch, app) = bundle("another-version");
        for version in ["1.2.2", "1.3.0", "1.2", "01.2.3", "v1.2.3"] {
            let mut tools = script(&answers(TEAM, version, "14.0", "Garim"));
            let refused = check(&app, SYSTEM, &mut tools);
            assert_eq!(refused, Err(BundleRefusal::Version), "{version}");
        }
    }

    #[test]
    fn the_minimum_system_follows_the_release_checkers_grammar() {
        let (_scratch, app) = bundle("minimum");
        let refused = Err(BundleRefusal::MinimumSystem);
        let cases = [
            ("14.0", [14, 0, 0], Ok(())),
            ("14.0.1", [14, 0, 0], refused),
            ("15.0", [14, 6, 1], refused),
            ("26.1", [26, 6, 2], Ok(())),
            // Lexicographic, not every field at or below: a lower minor
            // passes under a higher major, a higher patch under a higher
            // minor.
            ("14.7", [15, 0, 0], Ok(())),
            ("14.6.3", [14, 7, 0], Ok(())),
            ("15.0", [14, 9, 9], refused),
            ("14", SYSTEM, refused),
            ("14.x", SYSTEM, refused),
            ("14..0", SYSTEM, refused),
            ("1.2.3.4", SYSTEM, refused),
            ("014.0", SYSTEM, refused),
            ("4294967296.0", SYSTEM, refused),
        ];
        for (minimum, system, wanted) in cases {
            let mut tools = script(&answers(TEAM, VERSION, minimum, "Garim"));
            assert_eq!(check(&app, system, &mut tools), wanted, "{minimum}");
        }
    }

    /// For each wrong name a runnable header stands both at
    /// `Contents/MacOS/Garim` and where the name points, so neither an
    /// implementation that skips the name check nor one that builds a path
    /// from it passes. On a case-insensitive volume `garim` is the first
    /// file again, which changes nothing.
    #[test]
    fn an_executable_named_otherwise_is_refused_though_runnable_files_stand_there() {
        let (_scratch, app) = bundle("named-otherwise");
        let executables = app.join("Contents").join("MacOS");
        for name in ["garim", "Garim2", "../Garim", "a/Garim"] {
            write_header(&executables.join(name));
            write_header(&executables.join("Garim"));
            let mut tools = script(&answers(TEAM, VERSION, "14.0", name));
            let refused = check(&app, SYSTEM, &mut tools);
            assert_eq!(refused, Err(BundleRefusal::Architecture), "{name}");
        }
    }

    #[test]
    fn a_missing_executable_is_refused() {
        let (_scratch, app) = bundle("missing-executable");
        std::fs::remove_file(app.join("Contents").join("MacOS").join("Garim")).unwrap();
        let mut tools = script(&matching());
        let refused = check(&app, SYSTEM, &mut tools);
        assert_eq!(refused, Err(BundleRefusal::Architecture));
    }

    #[test]
    fn the_checks_stop_at_the_first_refusal() {
        let (_scratch, app) = bundle("stops");
        let unreadable = |at: usize| {
            let mut replies = matching();
            replies[at] = Reply::NotStarted;
            replies
        };
        let cases = [
            (unreadable(0), BundleRefusal::Unreadable, 1),
            (unreadable(2), BundleRefusal::Unreadable, 3),
            (
                answers("ZYXWV98765", VERSION, "14.0", "Garim"),
                BundleRefusal::Team,
                1,
            ),
            (
                answers(TEAM, "1.2.2", "14.0", "Garim"),
                BundleRefusal::Version,
                2,
            ),
            (
                answers(TEAM, VERSION, "27.0", "Garim"),
                BundleRefusal::MinimumSystem,
                3,
            ),
            (
                answers(TEAM, VERSION, "14.0", "Garim2"),
                BundleRefusal::Architecture,
                4,
            ),
        ];
        for (replies, kind, runs) in cases {
            let mut tools = script(&replies);
            assert_eq!(check(&app, SYSTEM, &mut tools), Err(kind));
            assert_eq!(tools.runs.len(), runs, "{kind:?}");
        }
    }

    #[test]
    fn the_expectation_is_none_unless_the_start_check_passed() {
        let version = Version::parse(VERSION).unwrap();
        let off = SelfVerdict::Off(crate::updater::SelfOff::NoTeamEntry);
        for verdict in [SelfVerdict::Pending, off] {
            assert!(
                UpdateExpected::held(&verdict, &version).is_none(),
                "{verdict:?}"
            );
        }
        let held = held();
        let expected = UpdateExpected::held(&held.verdict, &held.version).unwrap();
        assert_eq!(*expected.version, held.version);
        assert_eq!(*expected.team, Team::parse(TEAM).unwrap());
    }

    /// The real `plutil` and a real executable, each test asserting only
    /// what it set up itself: a property list it wrote, or this test
    /// binary.
    #[cfg(target_os = "macos")]
    mod real {
        use std::fs::File;

        use super::*;
        use crate::platform::update_unpack::SystemTools;

        /// Writes `Contents/Info.plist` into `app` with `entries`, each a
        /// key and the XML of its value.
        fn write_plist(app: &Path, entries: &[(&str, &str)]) -> PathBuf {
            let mut text = String::from(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n",
            );
            for (key, value) in entries {
                text.push_str(&format!("<key>{key}</key>{value}\n"));
            }
            text.push_str("</dict>\n</plist>\n");
            let plist = app.join("Contents").join("Info.plist");
            std::fs::write(&plist, text).unwrap();
            plist
        }

        fn matching_entries() -> [(&'static str, &'static str); 4] {
            [
                ("GarimDeveloperTeam", "<string>ABCDE12345</string>"),
                ("CFBundleShortVersionString", "<string>1.2.3</string>"),
                ("LSMinimumSystemVersion", "<string>14.0</string>"),
                ("CFBundleExecutable", "<string>Garim</string>"),
            ]
        }

        fn real_check(app: &Path) -> Result<(), BundleRefusal> {
            let held = held();
            let expected = UpdateExpected::held(&held.verdict, &held.version).unwrap();
            check_update_bundle(app, &expected, (SYSTEM, arm64()), &mut SystemTools, PASS)
        }

        #[test]
        fn plutil_gives_the_exact_five_lines_for_a_string_the_test_wrote() {
            let (_scratch, app) = bundle("real-five-lines");
            let plist = write_plist(&app, &matching_entries());
            let team = plist_string(&mut SystemTools, &plist, "GarimDeveloperTeam");
            assert_eq!(team.as_deref(), Some(TEAM));
            assert_eq!(real_check(&app), Ok(()));
        }

        #[test]
        fn plutil_refuses_a_number_and_a_missing_key() {
            let (_scratch, app) = bundle("real-number");
            let [_, version, minimum, executable] = matching_entries();
            let number = ("GarimDeveloperTeam", "<integer>5</integer>");
            let plist = write_plist(&app, &[number, version, minimum, executable]);
            let team = plist_string(&mut SystemTools, &plist, "GarimDeveloperTeam");
            assert_eq!(team, None);
            assert_eq!(real_check(&app), Err(BundleRefusal::Unreadable));
            let plist = write_plist(&app, &[version, minimum, executable]);
            let team = plist_string(&mut SystemTools, &plist, "GarimDeveloperTeam");
            assert_eq!(team, None);
            assert_eq!(real_check(&app), Err(BundleRefusal::Unreadable));
        }

        /// Read in place, nothing copied; the CI's macOS runner is arm64.
        #[test]
        fn this_test_binary_runs_here() {
            let exe = File::open(std::env::current_exe().unwrap()).unwrap();
            let wanted = running(std::env::consts::ARCH).unwrap();
            assert!(runs_here(exe, wanted));
        }
    }
}
