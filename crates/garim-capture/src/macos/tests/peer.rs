// SPDX-License-Identifier: GPL-3.0-or-later
//! The code-identity check inside this test process: it makes its own
//! identity and admits its own messages. That another build is refused is
//! proved only by `tests/macos_helper.rs`, with a second process.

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
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/macos");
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
    }
}

#[test]
fn no_file_of_the_backend_names_a_process_by_its_id() {
    let files = macos_files();
    assert!(files.iter().any(|f| f.ends_with("rendezvous.rs")));
    for file in files {
        assert!(!names_a_pid_call(&source(&file)), "{}", file.display());
    }
}

#[test]
fn every_unsafe_block_in_the_ffi_files_has_a_safety_line() {
    for file in ["mach.rs", "peer.rs", "pipe.rs", "spawn.rs"] {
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

/// The child's entry takes its inherited descriptors in one `unsafe`
/// block, with its SAFETY line, and has no other.
#[test]
fn the_backend_has_one_unsafe_block_the_take_of_the_inherited_ends() {
    let text = source(Path::new("backend.rs"));
    let unsafe_lines: Vec<&str> = text.lines().filter(|l| l.contains("unsafe")).collect();
    assert_eq!(unsafe_lines.len(), 1, "{unsafe_lines:?}");
    assert!(
        unsafe_lines[0].contains("unsafe { pipe::from_inherited() }"),
        "{unsafe_lines:?}"
    );
    assert_eq!(unsafe_without_safety(&text), Vec::<usize>::new());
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
        for name in PID_OWNER_NAMES {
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
