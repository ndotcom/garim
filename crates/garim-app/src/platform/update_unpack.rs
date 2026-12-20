// SPDX-License-Identifier: GPL-3.0-or-later
//! The unpack of a downloaded update into the update directory, and the
//! removal of the quarantine attribute from what it unpacked (ADR-0029).

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Why an unpack was refused. The caller logs the kind only: no path and
/// no tool output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnpackError {
    /// A path given was not absolute, or `new/` could not be made empty and
    /// private.
    Place,
    /// The unpack tool could not be started, was ended by a signal, or
    /// exited with an error.
    Tool,
    /// `new/` does not hold exactly one entry, a real directory named
    /// `Garim.app`.
    Entries,
    /// The quarantine attribute could not be removed, or is not proved
    /// absent.
    Quarantine,
}

/// Unpacks `zip` into `update_dir/new` with `/usr/bin/ditto -x -k`, as
/// Sparkle and Squirrel.Mac unpack zips (ADR-0029), and returns the path of
/// the one bundle there, with the quarantine attribute removed and proved
/// absent. Both paths must be absolute (so every path handed to a tool
/// begins with `/` and none can be read as an option), else
/// [`UnpackError::Place`] before anything is made or run. `new` is created
/// new, for the user only; something already at it is
/// [`UnpackError::Place`] and is left as it is. After `new` was made, any
/// error removes `new` (`remove_tree`) and `zip` before returning, both
/// best effort. What this does not decide: whether the bundle is Garim's,
/// and the links inside it (a real bundle has them); the bundle's checks
/// do. Not bounded here: what the archive unpacks to (the signed size and
/// hash bound the zip), and the time the tool takes (it blocks until the
/// tool ends). Logs nothing.
pub(crate) fn unpack_update(
    zip: &Path,
    update_dir: &Path,
    tools: &mut dyn RunTool,
) -> Result<PathBuf, UnpackError> {
    if !zip.is_absolute() || !update_dir.is_absolute() {
        return Err(UnpackError::Place);
    }
    let new = update_dir.join("new");
    create_new_dir(&new).map_err(|_| UnpackError::Place)?;
    let unpacked = unpack_into(zip, &new, tools);
    if unpacked.is_err() {
        super::update_dir::remove_tree(&new);
        let _ = std::fs::remove_file(zip);
    }
    unpacked
}

/// The tool that unpacks the release's zip.
const DITTO: &str = "/usr/bin/ditto";

/// The unpack into the made `new`, the one-entry rule, the quarantine step.
fn unpack_into(zip: &Path, new: &Path, tools: &mut dyn RunTool) -> Result<PathBuf, UnpackError> {
    let args = [
        OsStr::new("-x"),
        OsStr::new("-k"),
        zip.as_os_str(),
        new.as_os_str(),
    ];
    // Its output is not judged: "ditto returns 0 if everything is copied,
    // otherwise non-zero" (its manual).
    let unpacked = tools
        .run(Path::new(DITTO), &args)
        .is_ok_and(|output| output.status == Some(0));
    if !unpacked {
        return Err(UnpackError::Tool);
    }
    let app = the_one_bundle(new).ok_or(UnpackError::Entries)?;
    if !quarantine_removed(&app, tools) {
        return Err(UnpackError::Quarantine);
    }
    Ok(app)
}

/// `new/Garim.app` when `new` holds exactly one entry, named exactly
/// `Garim.app`, that is a real directory (a link is not); else `None`, a
/// listing that fails included.
fn the_one_bundle(new: &Path) -> Option<PathBuf> {
    let mut entries = std::fs::read_dir(new).ok()?;
    let only = entries.next()?.ok()?;
    if entries.next().is_some() || only.file_name() != "Garim.app" {
        return None;
    }
    let app = new.join("Garim.app");
    let real = std::fs::symlink_metadata(&app).is_ok_and(|meta| meta.file_type().is_dir());
    real.then_some(app)
}

/// Creates `dir`, which must not exist, for the user only (mode 0700).
#[cfg(unix)]
pub(super) fn create_new_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    std::fs::DirBuilder::new().mode(0o700).create(dir)
}

/// See the Unix arm; no mode is set here.
#[cfg(not(unix))]
pub(super) fn create_new_dir(dir: &Path) -> io::Result<()> {
    std::fs::create_dir(dir)
}

/// What a tool did. Its output is the caller's to look at and drop; it is
/// never logged or stored.
pub(crate) struct ToolOutput {
    /// The exit status; `None` when a signal ended it.
    pub(crate) status: Option<i32>,
    /// What it wrote to its standard output.
    pub(crate) stdout: Vec<u8>,
    /// What it wrote to its standard error.
    pub(crate) stderr: Vec<u8>,
}

/// Runs one program to its end.
pub(crate) trait RunTool {
    /// Runs `program` (an absolute path) with `args`, with NO environment
    /// variable at all and no standard input, and returns when it has
    /// ended. Fails when the program could not be started.
    fn run(&mut self, program: &Path, args: &[&OsStr]) -> io::Result<ToolOutput>;
}

/// The product's runner: the program itself, by its absolute path, with no
/// shell, no `PATH` lookup and nothing of this process's environment
/// (ADR-0029: "a cleared environment"). An inherited environment could
/// change what a tool does: `ditto`'s manual lists `DITTO_TEST_OPTIONS`,
/// `DITTONORSRC`, `DITTOKEEPBINARIESPATTERN` and `DITTOKEEPBINARIESDIR`.
/// It blocks until the tool ends; nothing here ends a child early.
pub(crate) struct SystemTools;

impl RunTool for SystemTools {
    /// `InvalidInput` for a `program` that is not absolute, before anything
    /// is started; the system's error when it cannot be started.
    fn run(&mut self, program: &Path, args: &[&OsStr]) -> io::Result<ToolOutput> {
        if !program.is_absolute() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "a program named by a relative path",
            ));
        }
        let output = Command::new(program)
            .args(args)
            .env_clear()
            .stdin(Stdio::null())
            .output()?;
        Ok(ToolOutput {
            status: output.status.code(),
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }
}

/// The tool that removes and lists extended attributes.
const XATTR: &str = "/usr/bin/xattr";

/// The attribute the system's check reads on a downloaded bundle.
const QUARANTINE: &str = "com.apple.quarantine";

/// Whether the quarantine attribute was removed from the bundle `app` (an
/// absolute path) and its whole tree, and then proved absent (ADR-0029:
/// remove, then prove; refuse only when it is still carried or the proof
/// is not clean). Two runs of `xattr`: `-d -r -s` removes it (`-s` acts on
/// a link itself, never its target), then `-r -s` lists every attribute
/// name of every item as `<path>: <name>` lines. Both must end by
/// themselves with status 0, the listing's error output must be empty, and
/// no line of the listing may name the attribute. Other attributes may be
/// present (some machines set `com.apple.provenance` on unpacked items,
/// others set none) and are not this step's to judge. Observed on macOS
/// 26.6.2: neither run walks into a directory through a link, and a root
/// that carries an attribute is listed with its path; tests pin both.
/// Output is looked at here and dropped.
fn quarantine_removed(app: &Path, tools: &mut dyn RunTool) -> bool {
    let xattr = Path::new(XATTR);
    let flag = OsStr::new;
    let removal = [
        flag("-d"),
        flag("-r"),
        flag("-s"),
        flag(QUARANTINE),
        app.as_os_str(),
    ];
    let removed = tools
        .run(xattr, &removal)
        .is_ok_and(|output| output.status == Some(0));
    if !removed {
        return false;
    }
    tools
        .run(xattr, &[flag("-r"), flag("-s"), app.as_os_str()])
        .is_ok_and(|proof| {
            proof.status == Some(0) && proof.stderr.is_empty() && !names_quarantine(&proof.stdout)
        })
}

/// Whether a listing of `xattr -r -s` names the quarantine attribute: a
/// line `<path>: com.apple.quarantine`, or the bare name, the form the
/// manual gives for a single file. A file name with a line break in it can
/// only make a line that looks like one, which refuses (the safe side); a
/// quarantined item's own line always ends in `: ` and the name.
fn names_quarantine(listing: &[u8]) -> bool {
    let name = QUARANTINE.as_bytes();
    listing.split(|byte| *byte == b'\n').any(|line| {
        line == name
            || line
                .strip_suffix(name)
                .is_some_and(|head| head.ends_with(b": "))
    })
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::ffi::OsString;
    use std::fs;
    use std::path::PathBuf;

    use super::*;
    use crate::instance::tests::Scratch;

    /// What a scripted run answers.
    #[derive(Clone, Copy)]
    enum Reply {
        /// Ended by itself with this status, output and error output.
        Exit(i32, &'static [u8], &'static [u8]),
        /// Ended by a signal.
        Signal,
        /// Could not be started.
        NotStarted,
    }

    const CLEAN: Reply = Reply::Exit(0, b"", b"");

    /// A runner that records every run and answers from a script. It
    /// touches no file, except that a run of `ditto` that starts calls
    /// `ditto_makes` with its last argument, to play the unpack.
    struct Script {
        runs: Vec<(PathBuf, Vec<OsString>)>,
        replies: VecDeque<Reply>,
        ditto_makes: fn(&Path),
    }

    fn script(replies: &[Reply]) -> Script {
        Script {
            runs: Vec::new(),
            replies: replies.iter().copied().collect(),
            ditto_makes: |_| {},
        }
    }

    impl RunTool for Script {
        fn run(&mut self, program: &Path, args: &[&OsStr]) -> io::Result<ToolOutput> {
            let args: Vec<OsString> = args.iter().map(|arg| arg.to_os_string()).collect();
            self.runs.push((program.to_path_buf(), args.clone()));
            let reply = self.replies.pop_front().expect("a run nobody scripted");
            if matches!(reply, Reply::NotStarted) {
                return Err(io::ErrorKind::NotFound.into());
            }
            if program == Path::new("/usr/bin/ditto") {
                (self.ditto_makes)(Path::new(args.last().unwrap()));
            }
            let output = |status, stdout: &[u8], stderr: &[u8]| ToolOutput {
                status,
                stdout: stdout.to_vec(),
                stderr: stderr.to_vec(),
            };
            Ok(match reply {
                Reply::Exit(code, stdout, stderr) => output(Some(code), stdout, stderr),
                _ => output(None, b"", b""),
            })
        }
    }

    /// `(program, arguments)` as the runs record them.
    fn run_of(program: &str, args: &[&OsStr]) -> (PathBuf, Vec<OsString>) {
        (
            PathBuf::from(program),
            args.iter().map(|arg| arg.to_os_string()).collect(),
        )
    }

    /// The two runs of the quarantine step on `app`, in order.
    fn quarantine_runs(app: &Path) -> Vec<(PathBuf, Vec<OsString>)> {
        let app = app.as_os_str();
        vec![
            run_of(
                "/usr/bin/xattr",
                &[
                    OsStr::new("-d"),
                    OsStr::new("-r"),
                    OsStr::new("-s"),
                    OsStr::new("com.apple.quarantine"),
                    app,
                ],
            ),
            run_of("/usr/bin/xattr", &[OsStr::new("-r"), OsStr::new("-s"), app]),
        ]
    }

    /// A listing as `xattr -r -s` gives it for a clean unpacked bundle on a
    /// machine that sets `com.apple.provenance`.
    const PROVENANCE: &[u8] =
        b"/u/new/Garim.app: com.apple.provenance\n/u/new/Garim.app/Contents: com.apple.provenance\n";

    /// A bundle path under a scratch directory; scripted runs never touch it.
    fn scripted_app(name: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new(name);
        let app = scratch.dir().join("new").join("Garim.app");
        (scratch, app)
    }

    #[test]
    fn the_quarantine_step_removes_then_proves() {
        let (_scratch, app) = scripted_app("q-runs");
        let mut tools = script(&[CLEAN, Reply::Exit(0, PROVENANCE, b"")]);
        assert!(quarantine_removed(&app, &mut tools));
        assert_eq!(tools.runs, quarantine_runs(&app));
    }

    #[test]
    fn a_removal_that_fails_refuses() {
        let (_scratch, app) = scripted_app("q-removal");
        for removal in [
            Reply::Exit(1, b"", b"xattr: [Errno 13] Permission denied"),
            Reply::Signal,
            Reply::NotStarted,
        ] {
            let mut tools = script(&[removal, CLEAN]);
            assert!(!quarantine_removed(&app, &mut tools));
            assert_eq!(tools.runs.len(), 1);
        }
    }

    #[test]
    fn a_proof_with_a_quarantine_line_refuses() {
        let (_scratch, app) = scripted_app("q-line");
        for listing in [
            &b"/u/new/Garim.app: com.apple.quarantine\n"[..],
            b"/u/new/Garim.app: com.apple.provenance\n/u/new/Garim.app/Contents/x: com.apple.quarantine\n",
            b"/u/new/Garim.app/Contents/x: com.apple.quarantine",
        ] {
            let mut tools = script(&[CLEAN, Reply::Exit(0, listing, b"")]);
            assert!(!quarantine_removed(&app, &mut tools));
        }
    }

    #[test]
    fn a_bare_quarantine_line_refuses() {
        let (_scratch, app) = scripted_app("q-bare");
        let mut tools = script(&[CLEAN, Reply::Exit(0, b"com.apple.quarantine\n", b"")]);
        assert!(!quarantine_removed(&app, &mut tools));
    }

    #[test]
    fn a_quarantine_proof_with_output_on_stderr_refuses() {
        let (_scratch, app) = scripted_app("q-stderr");
        let mut tools = script(&[CLEAN, Reply::Exit(0, PROVENANCE, b"x")]);
        assert!(!quarantine_removed(&app, &mut tools));
    }

    #[test]
    fn a_proof_that_exits_with_an_error_refuses() {
        let (_scratch, app) = scripted_app("q-exit");
        for proof in [
            Reply::Exit(1, PROVENANCE, b""),
            Reply::Signal,
            Reply::NotStarted,
        ] {
            let mut tools = script(&[CLEAN, proof]);
            assert!(!quarantine_removed(&app, &mut tools));
            assert_eq!(tools.runs.len(), 2);
        }
    }

    #[test]
    fn other_attributes_in_the_proof_are_ignored() {
        let (_scratch, app) = scripted_app("q-other");
        let listing = b"/u/new/Garim.app: com.apple.provenance\n\
            /u/new/Garim.app/Contents/x: com.apple.quarantine.not\n\
            /u/new/Garim.app/Contents/y: com.apple.FinderInfo\n";
        let mut tools = script(&[CLEAN, Reply::Exit(0, listing, b"")]);
        assert!(quarantine_removed(&app, &mut tools));
    }

    /// A scratch directory with the update directory `<scratch>/update`
    /// and a zip file in it. Every unpack in these tests is into such a
    /// directory.
    fn update_fixture(name: &str) -> (Scratch, PathBuf, PathBuf) {
        let scratch = Scratch::new(name);
        let dir = scratch.dir().join("update");
        fs::create_dir_all(&dir).unwrap();
        let zip = dir.join("Garim-0.1.1-macos-arm64.zip");
        fs::write(&zip, b"zip").unwrap();
        (scratch, zip, dir)
    }

    /// Plays an unpack that made one good bundle in `new`.
    fn makes_bundle(new: &Path) {
        fs::create_dir_all(new.join("Garim.app").join("Contents")).unwrap();
    }

    /// Whether anything, a link included, is at `path`.
    fn exists(path: &Path) -> bool {
        fs::symlink_metadata(path).is_ok()
    }

    /// The runs of a whole good unpack: the unpack, the removal, the proof.
    const GOOD: [Reply; 3] = [CLEAN, CLEAN, Reply::Exit(0, PROVENANCE, b"")];

    #[test]
    fn ditto_runs_by_absolute_path_with_these_arguments() {
        let (_scratch, zip, dir) = update_fixture("ditto-runs");
        let mut tools = script(&GOOD);
        tools.ditto_makes = makes_bundle;
        assert!(unpack_update(&zip, &dir, &mut tools).is_ok());
        let new = dir.join("new");
        let flags = [OsStr::new("-x"), OsStr::new("-k")];
        let args = [flags[0], flags[1], zip.as_os_str(), new.as_os_str()];
        assert_eq!(tools.runs[0], run_of("/usr/bin/ditto", &args));
    }

    #[test]
    fn a_relative_path_is_refused_before_anything_is_made_or_run() {
        let (_scratch, zip, dir) = update_fixture("relative");
        let relative = Path::new("update");
        for (zip, dir_given) in [
            (Path::new("Garim-0.1.1-macos-arm64.zip"), dir.as_path()),
            (zip.as_path(), relative),
        ] {
            let mut tools = script(&GOOD);
            let refused = unpack_update(zip, dir_given, &mut tools);
            assert_eq!(refused, Err(UnpackError::Place));
            assert!(tools.runs.is_empty());
        }
        assert!(!exists(&dir.join("new")));
        assert!(zip.is_file());
    }

    #[test]
    fn an_existing_new_is_refused_and_left_alone() {
        let (_scratch, zip, dir) = update_fixture("existing-new");
        let kept = dir.join("new").join("kept");
        fs::create_dir(dir.join("new")).unwrap();
        fs::write(&kept, b"x").unwrap();
        let mut tools = script(&GOOD);
        let refused = unpack_update(&zip, &dir, &mut tools);
        assert_eq!(refused, Err(UnpackError::Place));
        assert!(tools.runs.is_empty());
        assert!(kept.is_file());
        assert!(zip.is_file());
    }

    #[test]
    fn a_tool_that_fails_removes_new_and_the_zip() {
        let failures = [
            Reply::Exit(1, b"", b"ditto: error"),
            Reply::Signal,
            Reply::NotStarted,
        ];
        for (at, failure) in failures.into_iter().enumerate() {
            let (_scratch, zip, dir) = update_fixture("tool-fails");
            let mut tools = script(&[failure]);
            tools.ditto_makes = makes_bundle;
            let refused = unpack_update(&zip, &dir, &mut tools);
            assert_eq!(refused, Err(UnpackError::Tool), "case {at}");
            assert_eq!(tools.runs.len(), 1, "case {at}");
            assert!(!exists(&dir.join("new")), "case {at}");
            assert!(!exists(&zip), "case {at}");
        }
    }

    #[test]
    fn an_unpack_with_two_entries_or_a_linked_app_or_another_name_is_refused() {
        let makers: Vec<fn(&Path)> = vec![
            |new| {
                makes_bundle(new);
                fs::write(new.join("extra"), b"x").unwrap();
            },
            |new| fs::write(new.join("Garim.app"), b"x").unwrap(),
            |new| fs::create_dir(new.join("garim.app")).unwrap(),
            |_| {},
        ];
        // Last, so that its index is the same on every Unix: a link to a
        // directory beside `new`, which must survive the removal of `new`.
        #[cfg(unix)]
        let makers = {
            let mut makers = makers;
            makers.push(|new| {
                let real = new.parent().unwrap().join("real");
                fs::create_dir(&real).unwrap();
                std::os::unix::fs::symlink(&real, new.join("Garim.app")).unwrap();
            });
            makers
        };
        let linked = 4;
        for (at, maker) in makers.into_iter().enumerate() {
            let (_scratch, zip, dir) = update_fixture("entries");
            let mut tools = script(&GOOD);
            tools.ditto_makes = maker;
            let refused = unpack_update(&zip, &dir, &mut tools);
            assert_eq!(refused, Err(UnpackError::Entries), "case {at}");
            assert_eq!(tools.runs.len(), 1, "case {at}");
            assert!(!exists(&dir.join("new")), "case {at}");
            assert!(!exists(&zip), "case {at}");
            assert_eq!(dir.join("real").is_dir(), at == linked, "case {at}");
        }
    }

    #[test]
    fn quarantine_is_removed_then_proved_gone() {
        let (_scratch, zip, dir) = update_fixture("quarantine-order");
        let mut tools = script(&GOOD);
        tools.ditto_makes = makes_bundle;
        assert!(unpack_update(&zip, &dir, &mut tools).is_ok());
        let app = dir.join("new").join("Garim.app");
        assert_eq!(tools.runs.len(), 3);
        assert_eq!(tools.runs[1..], quarantine_runs(&app));
    }

    #[test]
    fn a_quarantine_refusal_removes_new_and_the_zip() {
        let (_scratch, zip, dir) = update_fixture("quarantine-refused");
        let quarantined = Reply::Exit(0, b"/u/new/Garim.app: com.apple.quarantine\n", b"");
        let mut tools = script(&[CLEAN, CLEAN, quarantined]);
        tools.ditto_makes = makes_bundle;
        let refused = unpack_update(&zip, &dir, &mut tools);
        assert_eq!(refused, Err(UnpackError::Quarantine));
        assert!(!exists(&dir.join("new")));
        assert!(!exists(&zip));
    }

    #[test]
    fn a_good_unpack_gives_the_bundles_path_and_keeps_the_zip() {
        let (_scratch, zip, dir) = update_fixture("good");
        let mut tools = script(&GOOD);
        tools.ditto_makes = makes_bundle;
        let app = unpack_update(&zip, &dir, &mut tools).unwrap();
        assert_eq!(app, dir.join("new").join("Garim.app"));
        assert!(app.is_dir());
        assert!(zip.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = fs::metadata(dir.join("new")).unwrap().permissions().mode();
            assert_eq!(mode & 0o077, 0);
        }
    }

    /// The real tools, on fixtures the tests make in their own scratch
    /// directories.
    #[cfg(target_os = "macos")]
    mod real {
        use std::fs;

        use super::super::*;
        use super::{PathBuf, Scratch, exists, update_fixture};

        /// Runs `program` through [`SystemTools`] with `args`.
        pub(super) fn tool(program: &str, args: &[&Path]) -> ToolOutput {
            let args: Vec<&OsStr> = args.iter().map(|arg| arg.as_os_str()).collect();
            SystemTools.run(Path::new(program), &args).unwrap()
        }

        /// Runs `program` and asserts that it exited 0. A failure names the
        /// program only, never what it wrote.
        pub(super) fn tool_ok(program: &str, args: &[&Path]) {
            assert_eq!(tool(program, args).status, Some(0), "{program}");
        }

        /// Packs the bundle `app` into `zip` as a release is packed.
        pub(super) fn pack(app: &Path, zip: &Path) {
            let flags = ["-c", "-k", "--keepParent"].map(Path::new);
            tool_ok("/usr/bin/ditto", &[flags[0], flags[1], flags[2], app, zip]);
        }

        /// `<scratch>/src/Garim.app` holding `Contents/x`.
        pub(super) fn source_bundle(scratch: &Scratch) -> PathBuf {
            let app = scratch.dir().join("src").join("Garim.app");
            fs::create_dir_all(app.join("Contents")).unwrap();
            fs::write(app.join("Contents").join("x"), b"x").unwrap();
            app
        }

        /// A bundle packed and unpacked by the real `ditto` alone, at
        /// `<scratch>/unpacked/Garim.app`.
        fn unpacked_bundle(name: &str) -> (Scratch, PathBuf) {
            let scratch = Scratch::new(name);
            let zip = scratch.dir().join("Garim.zip");
            pack(&source_bundle(&scratch), &zip);
            let out = scratch.dir().join("unpacked");
            fs::create_dir(&out).unwrap();
            tool_ok(
                "/usr/bin/ditto",
                &[Path::new("-x"), Path::new("-k"), &zip, &out],
            );
            (scratch, out.join("Garim.app"))
        }

        pub(super) fn write_quarantine(path: &Path) {
            let name = Path::new(QUARANTINE);
            let value = Path::new("0081;00000000;Test;");
            tool_ok(XATTR, &[Path::new("-w"), name, value, path]);
        }

        /// Writes the attribute `name` on `path` itself, as
        /// [`write_quarantine`] writes.
        fn write_attribute(path: &Path, name: &str) {
            let value = Path::new("1");
            tool_ok(XATTR, &[Path::new("-w"), Path::new(name), value, path]);
        }

        fn clear_quarantine(path: &Path) {
            tool_ok(XATTR, &[Path::new("-d"), Path::new(QUARANTINE), path]);
        }

        /// Whether `path` itself carries the attribute.
        pub(super) fn carries(path: &Path) -> bool {
            let name = Path::new(QUARANTINE);
            tool(XATTR, &[Path::new("-p"), name, path]).status == Some(0)
        }

        #[test]
        fn the_real_xattr_removes_and_proves() {
            let (_scratch, app) = unpacked_bundle("real-xattr");
            let inner = app.join("Contents").join("x");
            write_quarantine(&app);
            write_quarantine(&inner);
            assert!(carries(&app) && carries(&inner));
            assert!(quarantine_removed(&app, &mut SystemTools));
            assert!(!carries(&app));
            assert!(!carries(&inner));
        }

        /// Passes every run to [`SystemTools`] but the removal, which it
        /// answers as a success that did nothing.
        struct NoRemoval;

        impl RunTool for NoRemoval {
            fn run(&mut self, program: &Path, args: &[&OsStr]) -> io::Result<ToolOutput> {
                if args.first() == Some(&OsStr::new("-d")) {
                    return Ok(ToolOutput {
                        status: Some(0),
                        stdout: Vec::new(),
                        stderr: Vec::new(),
                    });
                }
                SystemTools.run(program, args)
            }
        }

        #[test]
        fn the_proof_alone_refuses_a_quarantined_root_and_a_quarantined_inner_file() {
            let (_scratch, app) = unpacked_bundle("real-proof");
            let inner = app.join("Contents").join("x");
            write_quarantine(&app);
            assert!(!quarantine_removed(&app, &mut NoRemoval), "the root");
            clear_quarantine(&app);
            write_quarantine(&inner);
            assert!(!quarantine_removed(&app, &mut NoRemoval), "an inner file");
            clear_quarantine(&inner);
            assert!(quarantine_removed(&app, &mut NoRemoval), "neither");
        }

        #[test]
        fn the_real_ditto_unpacks_a_bundle_made_by_ditto() {
            let (scratch, zip, dir) = update_fixture("real-ditto");
            fs::remove_file(&zip).unwrap();
            pack(&source_bundle(&scratch), &zip);
            let app = unpack_update(&zip, &dir, &mut SystemTools).unwrap();
            assert_eq!(app, dir.join("new").join("Garim.app"));
            assert_eq!(fs::read(app.join("Contents").join("x")).unwrap(), b"x");
            assert!(zip.is_file());
        }

        /// Passes every run to [`SystemTools`] and keeps what the tests
        /// below look at: the unpack's status, whether it left a link at
        /// `Garim.app/out`, and the proof's listing.
        struct Watch {
            new: PathBuf,
            ditto_status: Option<Option<i32>>,
            link_made: bool,
            proof: Vec<u8>,
        }

        fn watch(dir: &Path) -> Watch {
            Watch {
                new: dir.join("new"),
                ditto_status: None,
                link_made: false,
                proof: Vec::new(),
            }
        }

        impl RunTool for Watch {
            fn run(&mut self, program: &Path, args: &[&OsStr]) -> io::Result<ToolOutput> {
                let output = SystemTools.run(program, args)?;
                if program == Path::new("/usr/bin/ditto") {
                    self.ditto_status = Some(output.status);
                    let out = self.new.join("Garim.app").join("out");
                    self.link_made = fs::symlink_metadata(out).is_ok_and(|m| m.is_symlink());
                } else if args.first() == Some(&OsStr::new("-r")) {
                    self.proof.clone_from(&output.stdout);
                }
                Ok(output)
            }
        }

        #[test]
        fn xattr_does_not_follow_a_link_inside_the_bundle() {
            let (scratch, zip, dir) = update_fixture("real-link");
            let outside = scratch.dir().join("outside");
            fs::create_dir(&outside).unwrap();
            fs::write(outside.join("f"), b"f").unwrap();
            write_quarantine(&outside);
            write_quarantine(&outside.join("f"));
            let source = source_bundle(&scratch);
            std::os::unix::fs::symlink(&outside, source.join("Contents").join("d")).unwrap();
            fs::remove_file(&zip).unwrap();
            pack(&source, &zip);
            let mut tools = watch(&dir);
            let app = unpack_update(&zip, &dir, &mut tools).unwrap();
            let link = app.join("Contents").join("d");
            assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
            assert!(carries(&outside));
            assert!(carries(&outside.join("f")));
            // The two `carries` above prove that neither run walked through
            // the link. This holds too on a machine where no item carries
            // any attribute and the listing is empty.
            let listing = String::from_utf8(tools.proof).unwrap();
            let below_link = format!("{}/", link.display());
            assert!(!listing.lines().any(|line| line.starts_with(&below_link)));
        }

        /// When the root carries an attribute, the listing names it with
        /// the root's path, not as a bare name. The attribute is the
        /// test's own: whether the system sets any differs by machine.
        #[test]
        fn the_listing_names_the_root_with_its_path() {
            let scratch = Scratch::new("real-root-listed");
            let root = scratch.dir().join("Garim.app");
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("f"), b"f").unwrap();
            write_attribute(&root, "garim.test");
            let flags = ["-r", "-s"].map(Path::new);
            let listing = tool(XATTR, &[flags[0], flags[1], &root]);
            assert_eq!(listing.status, Some(0));
            let listing = String::from_utf8(listing.stdout).unwrap();
            let expected = format!("{}: garim.test", root.display());
            assert!(listing.lines().any(|line| line == expected));
        }

        /// CRC-32 (the zip format's, polynomial 0xEDB88320), bit by bit.
        fn crc32(data: &[u8]) -> u32 {
            let mut crc = !0_u32;
            for byte in data {
                crc ^= u32::from(*byte);
                for _ in 0..8 {
                    crc = if crc & 1 == 1 {
                        (crc >> 1) ^ 0xEDB8_8320
                    } else {
                        crc >> 1
                    };
                }
            }
            !crc
        }

        fn le16(out: &mut Vec<u8>, value: usize) {
            out.extend_from_slice(&u16::try_from(value).unwrap().to_le_bytes());
        }

        fn le32(out: &mut Vec<u8>, value: u32) {
            out.extend_from_slice(&value.to_le_bytes());
        }

        /// A zip of stored (uncompressed) entries, each `(name, Unix mode
        /// with its file-type bits, data)`, marked as made on Unix so that
        /// an unpacker reads the type from the external attributes: a link
        /// entry's data is its target.
        fn stored_zip(entries: &[(&str, u32, &[u8])]) -> Vec<u8> {
            let (mut out, mut central) = (Vec::new(), Vec::new());
            for (name, mode, data) in entries {
                let offset = u32::try_from(out.len()).unwrap();
                let size = u32::try_from(data.len()).unwrap();
                le32(&mut out, 0x0403_4b50);
                for value in [20, 0, 0, 0, 0] {
                    le16(&mut out, value); // version, flags, method, time, date
                }
                for value in [crc32(data), size, size] {
                    le32(&mut out, value);
                }
                le16(&mut out, name.len());
                le16(&mut out, 0);
                out.extend_from_slice(name.as_bytes());
                out.extend_from_slice(data);
                le32(&mut central, 0x0201_4b50);
                for value in [0x031E, 20, 0, 0, 0, 0] {
                    le16(&mut central, value); // made on Unix, needed, flags, method, time, date
                }
                for value in [crc32(data), size, size] {
                    le32(&mut central, value);
                }
                for value in [name.len(), 0, 0, 0, 0] {
                    le16(&mut central, value); // name, extra, comment, disk, internal
                }
                le32(&mut central, mode << 16);
                le32(&mut central, offset);
                central.extend_from_slice(name.as_bytes());
            }
            let central_at = u32::try_from(out.len()).unwrap();
            let central_size = u32::try_from(central.len()).unwrap();
            out.extend_from_slice(&central);
            le32(&mut out, 0x0605_4b50);
            for value in [0, 0, entries.len(), entries.len()] {
                le16(&mut out, value);
            }
            le32(&mut out, central_size);
            le32(&mut out, central_at);
            le16(&mut out, 0);
            out
        }

        /// The names in `dir`, sorted.
        fn names(dir: &Path) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(dir)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().into_string().unwrap())
                .collect();
            names.sort();
            names
        }

        /// The crafted archive's bundle and its link entry, which from
        /// `new/Garim.app` leads to `<update>/outside`.
        const LINK_ENTRIES: [(&str, u32, &[u8]); 2] = [
            ("Garim.app/", 0o040_755, b""),
            ("Garim.app/out", 0o120_755, b"../../outside"),
        ];

        /// The writer's link entry, alone, unpacks as a link, so a refusal
        /// in the test below is the tool's answer to a file written through
        /// a link and not to a plain file the writer made.
        fn the_link_entry_unpacks_as_a_link() {
            let control = Scratch::new("real-escape-control");
            fs::create_dir_all(control.dir()).unwrap();
            let zip = control.dir().join("link.zip");
            fs::write(&zip, stored_zip(&LINK_ENTRIES)).unwrap();
            let into = control.dir();
            tool_ok(
                "/usr/bin/ditto",
                &[Path::new("-x"), Path::new("-k"), &zip, &into],
            );
            let link = into.join("Garim.app").join("out");
            assert!(fs::symlink_metadata(link).unwrap().is_symlink());
        }

        /// ADR-0029's crafted archive: a link entry that leads out of the
        /// bundle to a real, empty, writable directory, then a file written
        /// through it. The target exists, so a refusal is the tool's and
        /// not a missing directory's. This test holds whatever the tool
        /// answers, as long as nothing lands in the target.
        #[test]
        fn a_zip_with_an_escaping_symlink_writes_nothing_outside() {
            the_link_entry_unpacks_as_a_link();
            let (scratch, zip, dir) = update_fixture("real-escape");
            let outside = dir.join("outside");
            fs::create_dir(&outside).unwrap();
            let [bundle, link] = LINK_ENTRIES;
            let archive = stored_zip(&[bundle, link, ("Garim.app/out/x", 0o100_644, b"x")]);
            fs::write(&zip, archive).unwrap();
            let zip_name = zip.file_name().unwrap().to_str().unwrap().to_owned();
            let mut tools = watch(&dir);
            let result = unpack_update(&zip, &dir, &mut tools);
            let status = tools.ditto_status.expect("the unpack ran");
            assert!(tools.link_made || status != Some(0), "{status:?}");
            assert!(outside.is_dir());
            assert!(names(&outside).is_empty());
            assert_eq!(names(&scratch.dir()), ["update"]);
            let mut expected = vec!["outside".to_owned()];
            if result.is_ok() {
                expected.extend(["new".to_owned(), zip_name]);
            }
            expected.sort();
            assert_eq!(names(&dir), expected);
        }

        /// Entries whose names climb out with `..` or are absolute paths
        /// outside the update directory: whatever the tool answers, none of
        /// them lands outside `new`.
        #[test]
        fn a_zip_entry_with_dot_dot_or_an_absolute_name_stays_inside_new() {
            let (scratch, zip, dir) = update_fixture("real-dot-dot");
            let absolute = scratch.dir().join("absolute-escape");
            let absolute_name = absolute.to_str().unwrap();
            let archive = stored_zip(&[
                ("Garim.app/", 0o040_755, b""),
                ("Garim.app/../../escape", 0o100_644, b"x"),
                (absolute_name, 0o100_644, b"x"),
            ]);
            fs::write(&zip, archive).unwrap();
            let zip_name = zip.file_name().unwrap().to_str().unwrap().to_owned();
            let mut tools = watch(&dir);
            let result = unpack_update(&zip, &dir, &mut tools);
            assert!(tools.ditto_status.is_some(), "the unpack ran");
            assert!(!exists(&scratch.dir().join("escape")));
            assert!(!exists(&dir.join("escape")));
            assert!(!exists(&absolute));
            assert_eq!(names(&scratch.dir()), ["update"]);
            let mut expected = Vec::new();
            if result.is_ok() {
                expected.extend(["new".to_owned(), zip_name]);
            }
            expected.sort();
            assert_eq!(names(&dir), expected);
        }

        /// A directory in the bundle that nobody may list hides what is in
        /// it from both runs of `xattr`, so the step must refuse.
        #[test]
        fn a_bundle_with_an_unreadable_directory_is_refused() {
            use std::os::unix::fs::PermissionsExt as _;
            let scratch = Scratch::new("real-shut");
            let app = scratch.dir().join("Garim.app");
            let shut = app.join("Contents").join("shut");
            fs::create_dir_all(&shut).unwrap();
            fs::write(shut.join("f"), b"f").unwrap();
            write_quarantine(&shut.join("f"));
            fs::set_permissions(&shut, fs::Permissions::from_mode(0o000)).unwrap();
            let removed = quarantine_removed(&app, &mut SystemTools);
            let reopened = fs::set_permissions(&shut, fs::Permissions::from_mode(0o700));
            reopened.unwrap();
            assert!(!removed);
        }
    }

    #[cfg(unix)]
    #[test]
    fn system_tools_runs_a_program_with_no_environment() {
        assert!(std::env::var_os("PATH").is_some());
        let output = SystemTools.run(Path::new("/usr/bin/env"), &[]).unwrap();
        assert_eq!(output.status, Some(0));
        // The length only: a failure must not print the test's environment.
        assert_eq!(output.stdout.len(), 0, "bytes of environment printed");
        assert!(output.stderr.is_empty());
    }

    #[test]
    fn system_tools_refuses_a_relative_program() {
        let refused = SystemTools.run(Path::new("env"), &[]).err().unwrap();
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput);
    }
}
