// SPDX-License-Identifier: GPL-3.0-or-later
//! The code-identity check inside this test process: it makes its own
//! identity and admits its own messages. That another build is refused is
//! proved only by `tests/macos_helper.rs`, with a second process.

use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::macos::mach;
use crate::macos::peer::{OwnIdentity, PeerError, checked};

const LONG: Duration = Duration::from_secs(30);

#[test]
fn own_identity_is_made_for_this_test_binary() {
    let own = OwnIdentity::of_this_process().unwrap();
    assert_eq!(own.code_hash_hex().len() % 2, 0);
    assert!(own.code_hash_hex().len() >= 40);
}

#[test]
fn own_requirement_names_the_designated_requirement_and_the_code_hash() {
    let own = OwnIdentity::of_this_process().unwrap();
    let text = own.requirement_text().unwrap();
    let clause = format!("cdhash H\"{}\"", own.code_hash_hex());
    assert!(text.ends_with(&clause), "{text}");
    assert!(text.len() > clause.len() + " and ".len(), "{text}");
}

#[test]
fn a_message_from_this_process_is_admitted() {
    let own = OwnIdentity::of_this_process().unwrap();
    let on = mach::reply_port().unwrap();
    let to = mach::make_send(&on).unwrap();
    mach::send(&to, 1, &[], None, LONG).unwrap();
    let got = mach::receive(&on, LONG).unwrap();
    assert_eq!(own.admits(&got.sender), Ok(()));
}

#[test]
fn a_token_of_no_process_is_no_such_peer() {
    let own = OwnIdentity::of_this_process().unwrap();
    let nobody = mach::AuditToken([0; 8]);
    assert!(matches!(own.admits(&nobody), Err(PeerError::NoSuchPeer(_))));
}

#[test]
fn only_status_zero_passes() {
    assert_eq!(checked(0, PeerError::Refused), Ok(()));
    let statuses = [-67050, -67030, -67065, -67062, -1, 1, i32::MIN, i32::MAX];
    for status in statuses {
        assert_eq!(checked(status, PeerError::Own), Err(PeerError::Own(status)));
        assert_eq!(
            checked(status, PeerError::NoSuchPeer),
            Err(PeerError::NoSuchPeer(status))
        );
        assert_eq!(
            checked(status, PeerError::Refused),
            Err(PeerError::Refused(status))
        );
    }
}

// Source-text tests: read by lines from LF or CRLF text.

/// A file under `src/macos/`, with CRLF line ends made LF.
fn source(relative: &Path) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/macos")
        .join(relative);
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

/// Every `.rs` file under `src/macos/`, relative to it.
fn macos_files() -> Vec<PathBuf> {
    rs_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src/macos"))
}

/// Every `.rs` file under `root`, relative to it.
fn rs_files(root: &Path) -> Vec<PathBuf> {
    let root = root.to_owned();
    let mut pending = vec![root.clone()];
    let mut files = Vec::new();
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().is_some_and(|e| e == "rs") {
                files.push(path.strip_prefix(&root).unwrap().to_owned());
            }
        }
    }
    files
}

/// Calls that name a process by its id. Spelled in pieces, so that this
/// file does not contain them.
const PID_CALLS: [&str; 9] = [
    concat!("task_name", "_for_pid"),
    concat!("task", "_for_pid"),
    concat!("kSecGuestAttribute", "Pid"),
    concat!("set", "_pid"),
    concat!("get", "ppid"),
    concat!("proc_pid", "info"),
    concat!("responsibility_get_pid", "_responsible_for_pid"),
    concat!("audit_token", "_to_pid"),
    concat!("proc_pid", "path"),
];

fn names_a_pid_call(text: &str) -> bool {
    text.lines()
        .any(|line| PID_CALLS.iter().any(|call| line.contains(call)))
}

/// The file that asks which process is responsible for this one, in the
/// helper build only. Spelled in pieces, so that this file does not
/// contain its name.
const RESPONSIBLE_FILE: &str = concat!("responsible", ".rs");

/// The backend's run-time lookup of a system function, and the system's
/// call beneath it. Spelled in pieces.
const LOOKUP: &str = concat!("system", "_function");
const SYSTEM_LOOKUP: &str = concat!("dl", "sym");

/// What makes the compiler read another file than a module's own: a
/// `path` attribute's value (its `path = "…"` line, also when the
/// attribute spreads over several lines) or the include macro. Spelled in
/// pieces.
const OTHER_FILE_DOORS: [&str; 3] = [
    concat!("pa", "th = \""),
    concat!("pa", "th=\""),
    concat!("include", "!("),
];

/// The lines of `text` that are not comments, trimmed.
fn code_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
}

/// Whether a code line of `text` opens a door to another file.
fn opens_another_file(text: &str) -> bool {
    code_lines(text).any(|line| OTHER_FILE_DOORS.iter().any(|door| line.contains(door)))
}

/// Lines (1-based) of `unsafe` blocks with no `// SAFETY:` comment above
/// their statement: continuation lines of the statement (not ending in
/// `;`, `{` or `}`) are passed over, then the comment lines just above.
fn unsafe_without_safety(text: &str) -> Vec<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let mut missing = Vec::new();
    for (at, line) in lines.iter().enumerate() {
        let code = line.trim();
        if code.starts_with("//") || !code.contains("unsafe {") {
            continue;
        }
        let mut above = at;
        while above > 0 {
            let previous = lines[above - 1].trim();
            let continues = !previous.starts_with("//")
                && !previous.is_empty()
                && !previous.ends_with([';', '{', '}']);
            if !continues {
                break;
            }
            above -= 1;
        }
        let documented = lines[..above]
            .iter()
            .rev()
            .map(|l| l.trim())
            .take_while(|l| l.starts_with("//"))
            .any(|l| l.starts_with("// SAFETY:"));
        if !documented {
            missing.push(at + 1);
        }
    }
    missing
}

#[test]
fn the_source_checks_read_lf_and_crlf_alike() {
    let call = PID_CALLS[4];
    for end in ["\n", "\r\n"] {
        let planted =
            format!("fn a() {{{end}    let p = {call}();{end}}}{end}").replace("\r\n", "\n");
        assert!(names_a_pid_call(&planted));
        let bare = ["fn a() {", "    let x = 1;", "    unsafe { f() };", "}"]
            .join(end)
            .replace("\r\n", "\n");
        assert_eq!(unsafe_without_safety(&bare), [3]);
        let documented = [
            "fn a() {",
            "    // SAFETY: why.",
            "    checked(",
            "        unsafe { f() },",
            "    );",
            "}",
        ]
        .join(end)
        .replace("\r\n", "\n");
        assert!(unsafe_without_safety(&documented).is_empty());
        let door = concat!("    pa", "th = \"x.rs\"");
        let attribute = ["#[cfg_attr(", "    all(),", door, ")]", "mod other;"]
            .join(end)
            .replace("\r\n", "\n");
        assert!(opens_another_file(&attribute));
        assert!(opens_another_file(concat!("#[pa", "th=\"x.rs\"]")));
        assert!(opens_another_file(concat!("include", "!(\"x\");")));
        let commented = ["// ", door].concat();
        assert!(!opens_another_file(&commented));
        let function = [
            "/// f",
            "fn f(",
            "    a: u8,",
            ") {",
            "    a;",
            "}",
            "fn g() {}",
        ]
        .join(end)
        .replace("\r\n", "\n");
        let lines: Vec<&str> = function.lines().collect();
        assert_eq!(function_span(&lines, "f"), 1..=5);
    }
}

#[test]
fn no_file_of_the_backend_names_a_process_by_its_id() {
    let files = macos_files();
    assert!(files.iter().any(|f| f.ends_with("rendezvous.rs")));
    // One file is passed over, by its whole path: the helper build's
    // question which process is responsible for this one, which validates
    // nobody and whose code the rows below pin. These rows guard against
    // mistakes, not evasion (a lookup re-exported under another name,
    // another run-time lookup, a path attribute in another crate pass).
    let others = files
        .iter()
        .filter(|f| f.as_path() != Path::new(RESPONSIBLE_FILE));
    for file in others {
        assert!(!names_a_pid_call(&source(file)), "{}", file.display());
    }
}

#[test]
fn every_unsafe_block_in_the_ffi_files_has_a_safety_line() {
    for file in [
        "mach.rs",
        "peer.rs",
        "pipe.rs",
        "spawn.rs",
        "hardened.rs",
        "enter.rs",
        RESPONSIBLE_FILE,
    ] {
        let text = source(Path::new(file));
        assert!(text.contains("unsafe {"), "{file}");
        assert_eq!(unsafe_without_safety(&text), Vec::<usize>::new(), "{file}");
    }
}

#[test]
fn the_protocol_and_the_helper_roles_have_no_unsafe() {
    for file in ["rendezvous.rs", "helper_roles.rs"] {
        let text = source(Path::new(file));
        assert!(!text.lines().any(|line| line.contains("unsafe")), "{file}");
    }
}

/// The capture child's entry takes its inherited descriptors in one
/// `unsafe` block, with its SAFETY line, and has no other: the word is on
/// one line of the file only, comments included.
#[test]
fn the_entry_has_one_unsafe_block_the_take_of_the_inherited_ends() {
    let text = source(Path::new("enter.rs"));
    let unsafe_lines: Vec<&str> = text.lines().filter(|l| l.contains("unsafe")).collect();
    assert_eq!(unsafe_lines.len(), 1, "{unsafe_lines:?}");
    assert!(
        unsafe_lines[0].contains("unsafe { pipe::from_inherited() }"),
        "{unsafe_lines:?}"
    );
    assert_eq!(unsafe_without_safety(&text), Vec::<usize>::new());
}

/// The take of the inherited ends moved to the entry: the backend's
/// child side asks no promise of its caller.
#[test]
fn the_backend_has_no_unsafe() {
    let text = source(Path::new("backend.rs"));
    let unsafe_lines: Vec<&str> = text.lines().filter(|l| l.contains("unsafe")).collect();
    assert_eq!(unsafe_lines, Vec::<&str>::new());
}

/// The lines of the item whose first line begins (after indentation) with
/// `head`, up to its closing brace: the first line after it that is
/// exactly `}`. Panics unless exactly one such item exists.
fn item_lines<'a>(text: &'a str, head: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = text.lines().collect();
    let starts: Vec<usize> = (0..lines.len())
        .filter(|at| lines[*at].trim_start().starts_with(head))
        .collect();
    assert_eq!(starts.len(), 1, "items beginning `{head}`");
    let start = starts[0];
    let length = lines[start..].iter().position(|l| *l == "}").unwrap();
    lines[start..=start + length].to_vec()
}

/// The code lines of the item beginning `head` ([`item_lines`]), trimmed,
/// with comment lines left out.
fn code_of<'a>(text: &'a str, head: &str) -> Vec<&'a str> {
    item_lines(text, head)
        .into_iter()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .collect()
}

/// Each of `needles` is on a line of `body`, the first of each in the
/// order given.
fn in_order(body: &[&str], item: &str, needles: [&str; 3]) {
    let order = needles.map(|needle| (needle, body.iter().position(|l| l.contains(needle))));
    for (needle, at) in order {
        assert!(at.is_some(), "{needle} not in `{item}`: {body:#?}");
    }
    assert!(order.is_sorted_by_key(|(_, at)| *at), "{order:?}");
}

/// The entry's refusals come in their pinned order, each before what the
/// next step touches: inside the first steps the hardening is read before
/// the token and the token before the inherited descriptors; the entry
/// runs those steps first, under the catch, then the camera thread, then
/// the run loop, and makes none of the checks itself; it ends with the
/// code the caught steps give (so a panic there ends with 3, not with a
/// refusal's 2). The first steps make no thread (the take needs that
/// none of the mode exists yet), and the entry is their one caller.
#[test]
fn the_entry_checks_in_its_order() {
    const CHECKS: [&str; 3] = ["process_is_hardened(", "endpoint_name(", "from_inherited("];
    let text = source(Path::new("enter.rs"));
    let steps = code_of(&text, "fn first_steps(");
    in_order(&steps, "first_steps", CHECKS);
    for thread in ["Builder::new(", "spawn("] {
        assert!(
            !steps.iter().any(|line| line.contains(thread)),
            "{thread} in `first_steps`: {steps:#?}"
        );
    }
    let entry = code_of(&text, "pub(crate) fn enter_with");
    let entry_order = [
        "caught(|| first_steps(",
        "Builder::new(",
        "serve_main_thread_until(",
    ];
    in_order(&entry, "enter_with", entry_order);
    assert!(
        entry
            .iter()
            .any(|line| line.contains("Err(code) => exit_now(code)")),
        "the caught code is not handed on: {entry:#?}"
    );
    for check in CHECKS {
        assert!(
            !entry.iter().any(|line| line.contains(check)),
            "{check} in `enter_with`: {entry:#?}"
        );
    }
    let calls: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//") && !line.starts_with("fn first_steps("))
        .filter(|line| names(line, "first_steps("))
        .collect();
    assert_eq!(calls.len(), 1, "{calls:?}");
}

/// The product's entry serves the child's camera system, whose cameras
/// report an interruption to the host, never the host's own `AvFoundation`,
/// whose cameras fail their receivers on one and end the child.
#[test]
fn the_product_entry_serves_the_child_system() {
    let text = source(Path::new("enter.rs"));
    let body: Vec<&str> = item_lines(&text, "pub(crate) fn enter_capture_process")
        .into_iter()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect();
    assert!(
        body.iter()
            .any(|line| line.contains("ChildAvFoundation::new")),
        "{body:#?}"
    );
    assert!(
        !body.iter().any(|line| names(line, "AvFoundation")),
        "{body:#?}"
    );
}

/// The lines of the item whose first line is exactly `first` (no
/// indentation, so a method of the same name does not match), up to its
/// closing brace, with comment lines left out. Panics unless exactly one
/// such line exists.
fn top_level_item<'a>(text: &'a str, first: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = text.lines().collect();
    let starts: Vec<usize> = (0..lines.len()).filter(|at| lines[*at] == first).collect();
    assert_eq!(starts.len(), 1, "lines exactly `{first}`");
    let start = starts[0];
    let length = lines[start..].iter().position(|l| *l == "}").unwrap();
    lines[start..=start + length]
        .iter()
        .copied()
        .filter(|line| !line.trim_start().starts_with("//"))
        .collect()
}

/// A camera opened by the child's system carries the system's own report
/// into the free `open`: no test can open a device, and a `None` here
/// would compile and give a child that fails on an interruption and ends.
#[test]
fn the_child_systems_open_passes_its_report() {
    let text = source(Path::new("mod.rs"));
    let body = top_level_item(&text, "impl Capture for ChildAvFoundation {");
    let has = |needle: &str| body.iter().any(|line| line.contains(needle));
    assert!(has("Some(Arc::clone(&self.report))"), "{body:#?}");
    assert!(has("open(device, request, report)"), "{body:#?}");
    let none_to_open = body
        .iter()
        .any(|line| names(line, "open(") && line.contains("None"));
    assert!(!none_to_open, "{body:#?}");
}

/// The free `open` hands the report it was given to the hand-off, whose
/// `Shared` decides between a report and a failure.
#[test]
fn the_free_open_hands_its_report_to_the_hand_off() {
    let text = source(Path::new("mod.rs"));
    let body = top_level_item(&text, "fn open(");
    assert!(
        body.iter()
            .any(|line| line.contains("report: Option<StateReport>")),
        "{body:#?}"
    );
    assert!(
        body.iter()
            .any(|line| line.contains("new_hand_off(") && line.contains(", report)")),
        "{body:#?}"
    );
    assert!(!body.iter().any(|line| line.contains("None")), "{body:#?}");
}

/// The entry reads the process's state only through the read-back of
/// `hardened.rs`.
#[test]
fn the_entry_reads_its_state_only_through_the_one_read() {
    let text = source(Path::new("enter.rs"));
    for call in ["sigaction", "getrlimit", "sigaltstack", "pthread_sigmask"] {
        assert!(!text.lines().any(|line| line.contains(call)), "{call}");
    }
    assert!(
        text.lines()
            .any(|line| line.contains("process_is_hardened("))
    );
}

/// Ways out of a process other than `exit_now` and things a mode could
/// read to decide alone. Spelled in pieces, so that this file does not
/// contain them.
const NOT_IN_THE_MODE: [&str; 5] = [
    concat!("process", "::exit"),
    concat!("libc", "::exit("),
    concat!("abort", "("),
    concat!("get", "ppid"),
    concat!("env", "::var"),
];

/// The capture mode ends only by `exit_now` (`_exit`, no exit handlers):
/// not by the runtime's or the C library's exit, nor by an abort. It never
/// asks for its parent and reads no environment variable.
#[test]
fn the_mode_exits_only_by_exit_now() {
    for file in ["enter.rs", "backend.rs"] {
        let text = source(Path::new(file));
        for name in NOT_IN_THE_MODE {
            assert!(
                !text.lines().any(|line| line.contains(name)),
                "{name} in {file}"
            );
        }
        assert!(
            text.lines().any(|line| line.contains("exit_now(")),
            "{file}"
        );
    }
}

/// The child's side of the backend is reached from one place outside the
/// tests: the entry, after its checks.
#[test]
fn serve_has_one_product_caller() {
    let product = macos_files()
        .into_iter()
        .filter(|f| !f.starts_with("tests") && f.as_path() != Path::new("tests.rs"));
    let mut callers = Vec::new();
    for file in product {
        let text = source(&file);
        let calls = text
            .lines()
            .filter(|line| !line.trim_start().starts_with("//"))
            .filter(|line| names(line, "serve("))
            .count();
        callers.extend(std::iter::repeat_n(file.clone(), calls));
    }
    assert_eq!(callers, [PathBuf::from("enter.rs")]);
}

/// Names of the child's pid and of the calls that signal, reap or watch
/// it, which only `spawn.rs` (and its tests) may hold. Spelled in pieces,
/// so that this file does not contain them.
const PID_OWNER_NAMES: [&str; 7] = [
    concat!("pid", "_t"),
    concat!("kill", "("),
    concat!("waitpid", "("),
    concat!("EVFILT", "_PROC"),
    concat!("waitid", "("),
    concat!("wait4", "("),
    concat!("posix", "_spawn"),
];

/// Names by which a process would reap its children by itself.
const SELF_REAPING_NAMES: [&str; 2] = [concat!("SIG", "CHLD"), concat!("SA_NO", "CLDWAIT")];

/// Whether `line` holds `name` as a name of its own: not as the tail of
/// a longer name, and not as a method (`child.kill()` of the standard
/// library's process is not the system call).
fn names(line: &str, name: &str) -> bool {
    line.match_indices(name).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        !before.is_some_and(|c| c == '.' || c == '_' || c.is_ascii_alphanumeric())
    })
}

#[test]
fn a_name_is_found_only_on_its_own() {
    for end in ["\n", "\r\n"] {
        let planted = concat!("let a = libc::", "kill", "(pid, 9);");
        let text = [planted, "child.kill();", "x_kill(1);"]
            .join(end)
            .replace("\r\n", "\n");
        let found: Vec<bool> = text
            .lines()
            .map(|line| names(line, PID_OWNER_NAMES[1]))
            .collect();
        assert_eq!(found, [true, false, false]);
    }
}

#[test]
fn only_the_spawn_files_name_the_childs_pid_or_signal_it() {
    let owners = [Path::new("spawn.rs"), Path::new("tests/spawn.rs")];
    let files = macos_files();
    assert!(files.iter().any(|f| f.ends_with("spawn.rs")));
    for file in files.iter().filter(|f| !owners.contains(&f.as_path())) {
        let text = source(file);
        // The helper build's question which process is responsible for
        // this one declares its signature with the pid type (a pid in, a
        // pid out); it may name nothing else the spawn owns.
        let excused = |name: &str| {
            file.as_path() == Path::new(RESPONSIBLE_FILE) && name == PID_OWNER_NAMES[0]
        };
        for name in PID_OWNER_NAMES.into_iter().filter(|name| !excused(name)) {
            let found = text.lines().any(|line| names(line, name));
            assert!(!found, "{name} in {}", file.display());
        }
    }
    // Each name the spawn uses is found there (it uses no `wait4`).
    let spawn = source(owners[0]);
    for name in PID_OWNER_NAMES.iter().filter(|n| !n.starts_with("wait4")) {
        assert!(spawn.lines().any(|line| names(line, name)), "{name}");
    }
}

#[test]
fn no_file_of_the_backend_reaps_children_by_itself() {
    for file in macos_files() {
        let text = source(&file);
        for name in SELF_REAPING_NAMES {
            let found = text.lines().any(|line| line.contains(name));
            assert!(!found, "{name} in {}", file.display());
        }
    }
}

/// The file that asks which process is responsible for this one is
/// compiled only into the helper build: its module is declared once,
/// directly under the `helper` feature's `cfg` line; no file of the
/// backend opens another file by a path attribute or the include macro;
/// and no file of the crate names that file.
#[test]
fn the_file_that_asks_who_is_responsible_is_only_in_the_helper_build() {
    let declaration = concat!("mod respon", "sible;");
    let text = source(Path::new("mod.rs"));
    let lines: Vec<&str> = text.lines().collect();
    let at: Vec<usize> = (0..lines.len())
        .filter(|at| lines[*at] == declaration)
        .collect();
    assert_eq!(at.len(), 1, "{declaration}");
    assert!(at[0] > 0 && lines[at[0] - 1] == "#[cfg(feature = \"helper\")]");
    for file in macos_files() {
        assert!(!opens_another_file(&source(&file)), "{}", file.display());
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = rs_files(&root);
    for reached in ["lib.rs", "handoff.rs"] {
        assert!(files.iter().any(|f| f.as_path() == Path::new(reached)));
    }
    for file in files {
        let text = std::fs::read_to_string(root.join(&file)).unwrap();
        let named = text.lines().any(|line| line.contains(RESPONSIBLE_FILE));
        assert!(!named, "{}", file.display());
    }
}

/// The code of the file that asks which process is responsible for this
/// one, line by line (comments and blank lines left out): it asks about
/// this process only, through the backend's one lookup, and answers no
/// pid. Whoever changes that code changes this list and says why.
#[test]
fn the_file_that_asks_who_is_responsible_is_exactly_this() {
    let pid = PID_OWNER_NAMES[0];
    let expected = [
        "use std::ffi::CStr;".to_owned(),
        "use super::spawn;".to_owned(),
        format!("const QUERY: &CStr = c\"{}\";", PID_CALLS[6]),
        format!("type Query = unsafe extern \"C\" fn(libc::{pid}) -> libc::{pid};"),
        "#[derive(Clone, Copy, PartialEq, Eq, Debug)]".to_owned(),
        "pub(super) enum Responsible {".to_owned(),
        "Itself,".to_owned(),
        "Another,".to_owned(),
        "Failed,".to_owned(),
        "Missing,".to_owned(),
        "}".to_owned(),
        "pub(super) fn responsible_of_this_process() -> Responsible {".to_owned(),
        format!("let Some(symbol) = spawn::{LOOKUP}(QUERY) else {{"),
        "return Responsible::Missing;".to_owned(),
        "};".to_owned(),
        "let query = unsafe { std::mem::transmute::<*mut libc::c_void, Query>(symbol) };"
            .to_owned(),
        "let own = unsafe { libc::getpid() };".to_owned(),
        "let answer = unsafe { query(own) };".to_owned(),
        "match answer {".to_owned(),
        "answer if answer <= 0 => Responsible::Failed,".to_owned(),
        "answer if answer == own => Responsible::Itself,".to_owned(),
        "_ => Responsible::Another,".to_owned(),
        "}".to_owned(),
        "}".to_owned(),
    ];
    let text = source(Path::new(RESPONSIBLE_FILE));
    let code: Vec<&str> = code_lines(&text).filter(|line| !line.is_empty()).collect();
    assert_eq!(code, expected);
}

/// A run-time lookup is a door past every rule that reads names: only the
/// spawn file calls the system's lookup, and only it and the file that
/// asks which process is responsible use the backend's (read as a name
/// of its own, [`names`]: this row's own name holds it as a tail).
#[test]
fn only_the_spawn_file_looks_system_functions_up() {
    let lookups = [Path::new("spawn.rs"), Path::new(RESPONSIBLE_FILE)];
    for file in macos_files() {
        let text = source(&file);
        let system = code_lines(&text).any(|line| line.contains(SYSTEM_LOOKUP));
        assert_eq!(system, file.as_path() == lookups[0], "{}", file.display());
        let backend = code_lines(&text).any(|line| names(line, LOOKUP));
        let owner = lookups.contains(&file.as_path());
        assert!(!backend || owner, "{}", file.display());
    }
}

/// The calls that make a process from an executable: the spawn and its
/// path-searching twin, each with its opening bracket (the family's other
/// names do not carry it right after the word). Spelled in pieces.
const SPAWN_CALLS: [&str; 2] = [concat!("posix", "_spawn("), concat!("posix", "_spawnp(")];
/// The attributes' own initialiser. Spelled in pieces.
const ATTRIBUTES_INIT: &str = concat!("posix", "_spawnattr_init(");
/// Other ways to make a process. Spelled in pieces.
const OTHER_PROCESS_MAKERS: [&str; 2] = [concat!("fo", "rk("), concat!("exe", "cv")];
/// The standard library's way to start a program. Spelled in pieces.
const COMMAND_NEW: &str = concat!("Command", "::new");

/// The numbers of `lines` (from 0) that the function `name` spans: from
/// the one code line that holds `fn name(` to the next line that is
/// exactly `}`. Panics unless exactly one such line exists.
fn function_span(lines: &[&str], name: &str) -> RangeInclusive<usize> {
    let head = format!("fn {name}(");
    let starts = code_lines_where(lines, |line| line.contains(&head));
    assert_eq!(starts.len(), 1, "lines with `{head}`");
    let start = starts[0];
    let length = lines[start..].iter().position(|l| *l == "}").unwrap();
    start..=start + length
}

/// The numbers of the lines of `lines` that are not comments and of which,
/// trimmed, `found` holds.
fn code_lines_where(lines: &[&str], found: impl Fn(&str) -> bool) -> Vec<usize> {
    let code = |line: &str| !line.starts_with("//") && found(line);
    (0..lines.len())
        .filter(|at| code(lines[*at].trim()))
        .collect()
}

/// Every spawn goes through the disclaim: the file's one call of the
/// spawn family lies in `spawn_disclaimed_by`, after that function has
/// made the attributes with the disclaim call it was handed, and is passed
/// those attributes; the attributes are built in one place, and the one
/// route to that function outside the tests hands it the system's call.
/// This guards against a mistake in `spawn.rs`, it proves nothing at run
/// time: that every spawn IS disclaimed is shown by the helper's rows, one
/// per route. No file of the backend's product starts a program through
/// the standard library.
#[test]
fn every_spawn_goes_through_the_disclaim() {
    let text = source(Path::new("spawn.rs"));
    let lines: Vec<&str> = text.lines().collect();
    let spawner = function_span(&lines, "spawn_disclaimed_by");
    let calls = code_lines_where(&lines, |l| SPAWN_CALLS.iter().any(|c| names(l, c)));
    assert_eq!(calls.len(), 1, "the spawn's calls: {calls:?}");
    let call = calls[0];
    assert!(spawner.contains(&call), "the spawn's call is outside");
    for maker in OTHER_PROCESS_MAKERS {
        assert_eq!(
            code_lines_where(&lines, |l| l.contains(maker)),
            Vec::<usize>::new(),
            "{maker}"
        );
    }
    // This span runs to the end of `impl Attributes` (the method's own
    // closing line is indented): harmless while it is that impl's only
    // function.
    let constructor = function_span(&lines, "closing_the_rest_disclaimed");
    let built = code_lines_where(&lines, |l| l.contains("= Attributes("));
    assert_eq!(built.len(), 1, "attributes built: {built:?}");
    assert!(
        constructor.contains(&built[0]),
        "built outside the constructor"
    );
    let inits = code_lines_where(&lines, |l| l.contains(ATTRIBUTES_INIT));
    assert_eq!(inits.len(), 1, "initialised: {inits:?}");
    let definition = "fn closing_the_rest_disclaimed(";
    let constructed = code_lines_where(&lines, |l| {
        names(l, "closing_the_rest_disclaimed(") && !l.contains(definition)
    });
    assert_eq!(constructed.len(), 1, "constructor called: {constructed:?}");
    let made = "let attributes = Attributes::closing_the_rest_disclaimed(disclaim)?;";
    let made_at = code_lines_where(&lines, |l| l == made);
    assert_eq!(made_at.len(), 1, "{made}");
    assert!(spawner.contains(&made_at[0]) && made_at[0] < call, "{made}");
    let closing = (call + 1..lines.len())
        .find(|at| matches!(lines[*at].trim(), ")" | ");" | "};"))
        .unwrap();
    let passed = lines[call..=closing]
        .iter()
        .any(|l| l.trim() == "&attributes.0,");
    assert!(passed, "the spawn is not passed the made attributes");
    let wrapper = function_span(&lines, "spawn_disclaimed_by_for_tests");
    let routes: Vec<usize> = code_lines_where(&lines, |l| names(l, "spawn_disclaimed_by("))
        .into_iter()
        .filter(|at| !spawner.contains(at) && !wrapper.contains(at))
        .collect();
    assert_eq!(routes.len(), 1, "routes: {routes:?}");
    assert!(
        function_span(&lines, "spawn_with").contains(&routes[0]),
        "route outside"
    );
    let route = lines[routes[0]];
    assert!(
        route.contains("spawn_disclaimed_by(disclaim_call(),"),
        "{route}"
    );
    let product = macos_files()
        .into_iter()
        .filter(|f| !f.starts_with("tests") && f.as_path() != Path::new("helper_roles.rs"));
    for file in product {
        let text = source(&file);
        let found = code_lines(&text).any(|line| line.contains(COMMAND_NEW));
        assert!(!found, "{COMMAND_NEW} in {}", file.display());
    }
}
