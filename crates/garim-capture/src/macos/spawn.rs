// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture child's start and its life seen from the host (ADR-0032).
//!
//! The child is started with `posix_spawn` under
//! `POSIX_SPAWN_CLOEXEC_DEFAULT`, so it holds none of the host's
//! descriptors (the one-instance lock among them) but the ones its file
//! actions make: `/dev/null` on 0, 1 and 2, the read end of the host's
//! pipe at [`CHILD_READS`] and the write end of its own at
//! [`CHILD_WRITES`] (Apple's `posix_spawnattr_setflags(3)`: a descriptor a
//! file action makes stays open). It stays in the host's process group and
//! session. Chromium starts its children under the same close-on-exec
//! default (it calls `posix_spawnp`) and keeps them in the launcher's
//! process group and session by default (`new_process_group` off;
//! `base/process/launch_mac.cc`).
//!
//! Every child is also disclaimed, so it is its own responsible process
//! and the system judges its use of the camera by its own code, not by the
//! host's grant: a file put at the executable's path after the bundle was
//! replaced is then judged by its own code and has no grant of Garim's
//! (ADR-0032's amendment of 2027-01-02), while Garim's own executable,
//! whose code is the application's, keeps the application's grant. This
//! is as Chromium does for a child that must be judged by its own code
//! (`LaunchOptions::disclaim_responsibility`, off by default). Chromium
//! sets it for its native messaging hosts, for Remote Desktop's permission
//! process, for ChromeDriver's browser in builds that set it, and for the
//! CDM utility (behind a feature) and the GPU process only when Chromium
//! itself is not its own responsible process. The disclaim call is looked
//! up at run time; when it is missing or refuses, the spawn fails before
//! any process is made, never by a plain spawn.
//!
//! One [`ChildProcess`] owns the pid: it alone signals and reaps it, under
//! one lock, so a pid that was reaped (and may now name another process)
//! is never signalled. After the exit event a child may not be waitable
//! yet (Chromium's "zombie death race", `base/process/kill_mac.cc`): its
//! blocking reap runs on a thread of its own with no lock held, and every
//! other caller waits on a condition variable for at most its own
//! timeout. No `waitpid(-1)` and no handler of the child-exit signal exist
//! here: a host that reaped children by itself would break "our pid until
//! we reap it".

use std::ffi::{CStr, c_char};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use libc::pid_t;

use crate::process::seams::Exited;

/// Where the child finds the read end of the host's pipe to it.
pub(crate) const CHILD_READS: RawFd = 3;
/// Where the child finds the write end of its pipe to the host.
pub(crate) const CHILD_WRITES: RawFd = 4;
/// The lowest number a source of a `dup2` action is moved to, above
/// every target.
const ABOVE_TARGETS: RawFd = 5;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // One state value, written in one statement: a panic elsewhere leaves
    // nothing half-done.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn errno() -> i32 {
    io::Error::last_os_error().raw_os_error().unwrap_or(0)
}

/// What a non-blocking look at the child found.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Probe {
    /// It has not exited.
    Running,
    /// It was reaped now (with its raw status), or was not ours to reap
    /// any more (`ECHILD`: no status).
    Reaped(Option<i32>),
}

/// What registering for the exit event found.
pub(crate) enum Registered {
    /// Registered: the closure waits at most its argument for the event.
    Watching(Box<dyn FnMut(Duration) -> Event + Send>),
    /// The process is gone already (dead or dying): counts as the event.
    Gone,
    /// No event can be waited for (no kqueue).
    Unavailable,
}

/// How one wait for the exit event ended.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Event {
    /// The process is dead or dying.
    Exited,
    /// The timeout passed.
    TimedOut,
    /// No event could be waited for (no kqueue), or the wait reported an
    /// event error other than "no such process".
    Unavailable,
}

/// The system steps the life of a child is made of; the product's are
/// the real calls, a test's are scripted. Pids are the system's numbers.
pub(crate) trait ProcessOps: Send + Sync {
    /// The non-blocking reap.
    fn probe(&self, pid: i32) -> Probe;
    /// Registers for the exit event, without waiting; called under the
    /// state lock while the child is not reaped.
    fn register_exit(&self, pid: i32) -> Registered;
    /// The blocking reap; the raw status, or `None` when there was none.
    fn reap(&self, pid: i32) -> Option<i32>;
    /// Sends SIGKILL.
    fn kill(&self, pid: i32);
    /// Runs `work` on a new thread; false when no thread could be made.
    fn start_reaper(&self, work: Box<dyn FnOnce() + Send>) -> bool;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Life {
    Running,
    /// A reap thread exists and is in its blocking reap.
    Reaping,
    Reaped,
}

struct Inner {
    pid: pid_t,
    ops: Arc<dyn ProcessOps>,
    life: Mutex<Life>,
    changed: Condvar,
    #[cfg(test)]
    kills: std::sync::atomic::AtomicU64,
    /// The timeouts the waits for a reap were handed.
    #[cfg(test)]
    reap_waits: Mutex<Vec<Duration>>,
}

/// A started child: the one owner of its pid. No `Debug`; the pid is
/// not handed out outside the tests and the helper's roles.
pub(crate) struct ChildProcess {
    inner: Arc<Inner>,
}

impl Inner {
    fn reaped(&self, life: &mut Life, status: Option<i32>) {
        *life = Life::Reaped;
        record_reap(self.pid, status);
        self.changed.notify_all();
    }

    /// The blocking reap on a thread of its own, with no lock held; the
    /// state becomes `Reaping` only when the thread exists (a state stuck
    /// in `Reaping` with no thread would refuse every later start). The
    /// thread is made while the caller holds the state lock: a bounded
    /// system call, not a wait, and it keeps the made-or-not decision and
    /// the state change in one step.
    fn start_reaper(self: &Arc<Inner>, life: &mut Life) -> bool {
        let inner = Arc::clone(self);
        let work = Box::new(move || {
            let status = inner.ops.reap(inner.pid);
            let mut life = lock(&inner.life);
            inner.reaped(&mut life, status);
        });
        let started = self.ops.start_reaper(work);
        if started {
            *life = Life::Reaping;
        }
        started
    }

    /// Under the lock, never waiting.
    fn probe(&self, life: &mut Life) -> bool {
        match *life {
            Life::Reaped => true,
            Life::Reaping => false,
            Life::Running => match self.ops.probe(self.pid) {
                Probe::Reaped(status) => {
                    self.reaped(life, status);
                    true
                }
                Probe::Running => false,
            },
        }
    }
}

impl ChildProcess {
    fn new(pid: pid_t, ops: Arc<dyn ProcessOps>) -> ChildProcess {
        ChildProcess {
            inner: Arc::new(Inner {
                pid,
                ops,
                life: Mutex::new(Life::Running),
                changed: Condvar::new(),
                #[cfg(test)]
                kills: std::sync::atomic::AtomicU64::new(0),
                #[cfg(test)]
                reap_waits: Mutex::new(Vec::new()),
            }),
        }
    }

    /// A child whose system steps are `ops`'s: the tests' seam.
    #[cfg(test)]
    pub(crate) fn with_ops(pid: i32, ops: Arc<dyn ProcessOps>) -> ChildProcess {
        ChildProcess::new(pid, ops)
    }

    /// How many times a signal was sent.
    #[cfg(test)]
    pub(crate) fn kills(&self) -> u64 {
        self.inner.kills.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// The child's pid, for the tests and the helper's roles that watch it.
    #[cfg(any(test, feature = "helper"))]
    pub(crate) fn pid(&self) -> i32 {
        self.inner.pid
    }

    /// After the exit event: the state judged again under the lock, and
    /// the reap waited for at most `left()`. When the reap thread cannot be
    /// made it answers with the non-blocking probe, so right after the
    /// exit event it can say false although time is left (only when a
    /// thread cannot be created).
    fn after_exit_event(&self, left: impl Fn() -> Duration) -> bool {
        let mut life = lock(&self.inner.life);
        if *life == Life::Running && !self.inner.start_reaper(&mut life) {
            return self.inner.probe(&mut life);
        }
        self.wait_reaped(life, left())
    }

    /// Waits on the condition variable, at most `timeout`, while a reap
    /// thread reaps.
    fn wait_reaped(&self, life: MutexGuard<'_, Life>, timeout: Duration) -> bool {
        #[cfg(test)]
        lock(&self.inner.reap_waits).push(timeout);
        let (life, _) = self
            .inner
            .changed
            .wait_timeout_while(life, timeout, |life| *life == Life::Reaping)
            .unwrap_or_else(PoisonError::into_inner);
        *life == Life::Reaped
    }

    /// Whether the state lock is held now, for the tests' seam.
    #[cfg(test)]
    pub(crate) fn life_is_locked(&self) -> bool {
        matches!(
            self.inner.life.try_lock(),
            Err(std::sync::TryLockError::WouldBlock)
        )
    }

    /// The timeouts handed to the waits for a reap, for the tests.
    #[cfg(test)]
    pub(crate) fn reap_waits(&self) -> Vec<Duration> {
        lock(&self.inner.reap_waits).clone()
    }
}

impl Exited for ChildProcess {
    fn has_exited(&self) -> bool {
        self.inner.probe(&mut lock(&self.inner.life))
    }

    /// At most `timeout` in all: the clock is read once here, and each
    /// later wait (the exit event's, then the reap's) gets only what is
    /// left. The exit event is registered while the state says the child
    /// runs, under the state lock: nobody reaps without that lock, so the
    /// pid is still this child's. A child already being reaped, or reaped,
    /// is never registered for: after its reap the pid may name another
    /// process. A wait that ends without the event judges the state once
    /// more under the lock, so a reap by another caller meanwhile is seen.
    fn wait(&self, timeout: Duration) -> bool {
        let entered = Instant::now();
        let left = || timeout.saturating_sub(entered.elapsed());
        let mut life = lock(&self.inner.life);
        let state = *life;
        let registered = match state {
            Life::Reaped => return true,
            Life::Reaping => return self.wait_reaped(life, left()),
            Life::Running => {
                if self.inner.probe(&mut life) {
                    return true;
                }
                // One `kevent` that registers and does not wait, under the
                // lock: a bounded system call, as the reap thread's
                // creation is.
                self.inner.ops.register_exit(self.inner.pid)
            }
        };
        drop(life);
        let event = match registered {
            Registered::Watching(mut wait) => wait(left()),
            Registered::Gone => Event::Exited,
            Registered::Unavailable => Event::Unavailable,
        };
        match event {
            Event::Exited => self.after_exit_event(left),
            Event::TimedOut | Event::Unavailable => self.has_exited(),
        }
    }

    fn terminate(&self) {
        let life = lock(&self.inner.life);
        // `Reaping` is entered only once the process is dead or dying, or
        // by the drop; and the instant after the reap thread's `waitpid`
        // returned and before it takes the lock, the pid is free already.
        if *life == Life::Running {
            #[cfg(test)]
            self.inner
                .kills
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.inner.ops.kill(self.inner.pid);
        }
    }
}

impl Drop for ChildProcess {
    /// A child not yet reaped is reaped by a thread of its own, unless one
    /// runs already; if none can be made the zombie stays until the host
    /// ends.
    fn drop(&mut self) {
        let mut life = lock(&self.inner.life);
        if *life == Life::Running {
            self.inner.start_reaper(&mut life);
        }
    }
}

/// The real system steps.
struct System;

impl ProcessOps for System {
    fn probe(&self, pid: i32) -> Probe {
        let mut status = 0;
        loop {
            // SAFETY: `status` is a valid out-pointer; WNOHANG never
            // blocks; `pid` is this owner's unreaped child (one lock).
            let got = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
            match got {
                0 => return Probe::Running,
                got if got == pid => return Probe::Reaped(Some(status)),
                _ if errno() == libc::EINTR => {}
                _ if errno() == libc::ECHILD => return Probe::Reaped(None),
                _ => return Probe::Running,
            }
        }
    }

    fn register_exit(&self, pid: i32) -> Registered {
        register_exit_of(pid)
    }

    fn reap(&self, pid: i32) -> Option<i32> {
        let mut status = 0;
        loop {
            // SAFETY: `status` is a valid out-pointer; `pid` is this
            // owner's child, dead or dying, which nobody else reaps.
            let got = unsafe { libc::waitpid(pid, &mut status, 0) };
            if got == pid {
                return Some(status);
            }
            if errno() != libc::EINTR {
                return None;
            }
        }
    }

    fn kill(&self, pid: i32) {
        // SAFETY: sends a signal only; `pid` is unreaped (the caller holds
        // the lock in `Running`), so it still names this child.
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }

    fn start_reaper(&self, work: Box<dyn FnOnce() + Send>) -> bool {
        std::thread::Builder::new()
            .name(String::from("garim-capture-reap"))
            .spawn(work)
            .is_ok()
    }
}

/// `timeout` as a `timespec`.
fn timespec(timeout: Duration) -> libc::timespec {
    libc::timespec {
        tv_sec: libc::time_t::try_from(timeout.as_secs()).unwrap_or(libc::time_t::MAX),
        tv_nsec: libc::c_long::from(timeout.subsec_nanos()),
    }
}

/// The registration of `pid`'s exit event, once.
fn exit_change(pid: i32) -> libc::kevent {
    libc::kevent {
        ident: pid.unsigned_abs() as usize,
        filter: libc::EVFILT_PROC,
        flags: libc::EV_ADD | libc::EV_ONESHOT,
        fflags: libc::NOTE_EXIT,
        data: 0,
        udata: std::ptr::null_mut(),
    }
}

/// Registers for `pid`'s exit event in a kqueue of its own, without
/// waiting. Also for a process that is not a child: it signals and reaps
/// nothing.
fn register_exit_of(pid: i32) -> Registered {
    // SAFETY: makes a new descriptor or fails; no memory is passed.
    let kq = unsafe { libc::kqueue() };
    if kq < 0 {
        return Registered::Unavailable;
    }
    // SAFETY: `kqueue` returned a new descriptor nothing else owns.
    let kq = unsafe { OwnedFd::from_raw_fd(kq) };
    let change = exit_change(pid);
    let no_wait = timespec(Duration::ZERO);
    // SAFETY: one change and no room for events, as the counts say, so
    // the call only registers; `no_wait` lives for the call; `kq` is
    // owned here.
    let n = unsafe {
        libc::kevent(
            kq.as_raw_fd(),
            &change,
            1,
            std::ptr::null_mut(),
            0,
            &no_wait,
        )
    };
    match n {
        n if n >= 0 => Registered::Watching(Box::new(move |timeout| exit_on(&kq, timeout))),
        _ if errno() == libc::ESRCH => Registered::Gone,
        _ => Registered::Unavailable,
    }
}

/// Waits at most `timeout` on `kq` for the exit event registered there (a
/// retry after a signal gets only what is left). After two interruptions
/// by a signal it says `TimedOut` although time may be left, so a wait
/// can end a little early.
fn exit_on(kq: &OwnedFd, timeout: Duration) -> Event {
    let entered = Instant::now();
    for _ in 0..2 {
        let wait = timespec(timeout.saturating_sub(entered.elapsed()));
        let mut event = exit_change(0);
        // SAFETY: no changes and room for one event, as the counts say;
        // `wait` lives for the call; `kq` is borrowed for it.
        let n = unsafe { libc::kevent(kq.as_raw_fd(), std::ptr::null(), 0, &mut event, 1, &wait) };
        match n {
            0 => return Event::TimedOut,
            n if n > 0 => {
                let error = event.flags & libc::EV_ERROR != 0;
                return if !error || event.data == libc::ESRCH as isize {
                    Event::Exited
                } else {
                    Event::Unavailable
                };
            }
            _ if errno() == libc::EINTR => {}
            _ => return Event::Unavailable,
        }
    }
    Event::TimedOut
}

/// What to start: the executable, its arguments after its own name, and
/// the child's two ends in the host, which become [`CHILD_READS`] and
/// [`CHILD_WRITES`] in the child.
pub(crate) struct SpawnPlan<'a> {
    pub(crate) exe: &'a CStr,
    pub(crate) args: &'a [&'a CStr],
    pub(crate) to_child: RawFd,
    pub(crate) from_child: RawFd,
}

/// `fd` duplicated at [`ABOVE_TARGETS`] or above, close-on-exec, owned.
fn above_targets(fd: RawFd) -> io::Result<OwnedFd> {
    // SAFETY: duplicates a descriptor the caller holds open for the call.
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, ABOVE_TARGETS) };
    if copy < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `fcntl` returned a new descriptor nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(copy) })
}

/// Fails with the error code `code` unless it is zero.
fn checked(code: i32) -> io::Result<()> {
    if code == 0 {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code))
    }
}

/// The spawn's file actions, destroyed when dropped.
struct FileActions(libc::posix_spawn_file_actions_t);

impl FileActions {
    /// Actions that open `/dev/null` on 0, 1 and 2.
    fn with_null_streams() -> io::Result<FileActions> {
        let mut actions = std::ptr::null_mut();
        // SAFETY: a valid out-pointer for the actions object.
        checked(unsafe { libc::posix_spawn_file_actions_init(&mut actions) })?;
        let mut actions = FileActions(actions);
        actions.open(0, c"/dev/null", libc::O_RDONLY)?;
        actions.open(1, c"/dev/null", libc::O_WRONLY)?;
        actions.open(2, c"/dev/null", libc::O_WRONLY)?;
        Ok(actions)
    }

    fn open(&mut self, fd: RawFd, path: &CStr, flags: i32) -> io::Result<()> {
        // SAFETY: `self.0` was initialised; `path` is a C string the call
        // copies.
        checked(unsafe {
            libc::posix_spawn_file_actions_addopen(&mut self.0, fd, path.as_ptr(), flags, 0)
        })
    }

    fn dup2(&mut self, from: RawFd, to: RawFd) -> io::Result<()> {
        // SAFETY: `self.0` was initialised; numbers only.
        checked(unsafe { libc::posix_spawn_file_actions_adddup2(&mut self.0, from, to) })
    }
}

impl Drop for FileActions {
    fn drop(&mut self) {
        // SAFETY: `self.0` was initialised and is destroyed once.
        unsafe { libc::posix_spawn_file_actions_destroy(&mut self.0) };
    }
}

/// The spawn's attributes, destroyed when dropped.
struct Attributes(libc::posix_spawnattr_t);

/// The system's disclaim call, as looked up: the attributes and whether
/// their child is disclaimed, returning an error number.
pub(crate) type Disclaim =
    unsafe extern "C" fn(*mut libc::posix_spawnattr_t, libc::c_int) -> libc::c_int;

impl Attributes {
    /// Attributes whose only flag is `POSIX_SPAWN_CLOEXEC_DEFAULT` and
    /// whose child is its own responsible process, so that the system
    /// judges what it may use (the camera) by the child's own code and not
    /// by this process's grant. Fails with `ErrorKind::Unsupported` when
    /// `disclaim` is `None`, and with its error number when it refuses;
    /// each failure is logged once, in fixed words.
    fn closing_the_rest_disclaimed(disclaim: Option<Disclaim>) -> io::Result<Attributes> {
        // A failed start's error carries no cause to its caller; these two
        // lines tell this failure from every other one in a user's log.
        let Some(disclaim) = disclaim else {
            tracing::warn!("the spawn's disclaim call is missing");
            return Err(io::Error::from(io::ErrorKind::Unsupported));
        };
        let mut attributes = std::ptr::null_mut();
        // SAFETY: a valid out-pointer for the attributes object.
        checked(unsafe { libc::posix_spawnattr_init(&mut attributes) })?;
        let mut attributes = Attributes(attributes);
        let flags = libc::POSIX_SPAWN_CLOEXEC_DEFAULT as libc::c_short;
        // SAFETY: `attributes.0` was initialised.
        checked(unsafe { libc::posix_spawnattr_setflags(&mut attributes.0, flags) })?;
        // SAFETY: `attributes.0` was initialised by `posix_spawnattr_init`;
        // the second parameter is `int` in Chromium and Firefox and `bool`
        // in LLDB, and 1 is valid for both.
        let refused = checked(unsafe { disclaim(&mut attributes.0, 1) });
        if refused.is_err() {
            tracing::warn!("the spawn's disclaim call refused");
        }
        refused?;
        Ok(attributes)
    }
}

/// The function `name` exported by an image already loaded in this
/// process; `None` when none exports it.
pub(super) fn system_function(name: &CStr) -> Option<*mut libc::c_void> {
    // SAFETY: `name` is NUL-terminated; `RTLD_DEFAULT` searches the images
    // already loaded and loads nothing.
    let symbol = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!symbol.is_null()).then_some(symbol)
}

/// The system call that makes a spawn's child its own responsible process
/// (`libquarantine`, re-exported by libSystem).
const DISCLAIM: &CStr = c"responsibility_spawnattrs_setdisclaim";

/// The disclaim call of this system; `None` when no loaded image exports
/// it. The call is exported by the system's libraries and declared in no
/// SDK header, so it is looked up at run time.
fn disclaim_call() -> Option<Disclaim> {
    let symbol = system_function(DISCLAIM)?;
    // SAFETY: the symbol of this name has this signature: a pointer to the
    // attributes and an int, returning an error number, as Chromium's
    // `base/process/launch_mac.cc`, Firefox's `process_util_mac.mm` and
    // LLDB's `PosixSpawnResponsible.h` call it (Chromium and Firefox
    // declare the first parameter as `posix_spawnattr_t` and pass its
    // address; LLDB declares a pointer); it is not null (checked by the
    // lookup), and a data pointer from `dlsym` and a function pointer have
    // the same size here.
    Some(unsafe { std::mem::transmute::<*mut libc::c_void, Disclaim>(symbol) })
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: `self.0` was initialised and is destroyed once.
        unsafe { libc::posix_spawnattr_destroy(&mut self.0) };
    }
}

/// Starts the child of `plan`. Its two ends are first duplicated above
/// every target (a host started with closed standard streams gets low
/// numbers from `pipe`, and a pair crossed onto 4 and 3 would overwrite
/// itself); the duplicates are closed here whatever happens, as the
/// caller closes the originals once this returns: a copy left open would
/// keep the host from ever seeing the child's end of file. The child gets
/// the host's environment. Fails with the system's error when anything
/// cannot be set up or the spawn itself fails, and, before any process is
/// made, when the system's disclaim call is missing or refuses.
pub(crate) fn spawn(plan: &SpawnPlan<'_>) -> io::Result<ChildProcess> {
    let reads = above_targets(plan.to_child)?;
    let writes = above_targets(plan.from_child)?;
    let mut actions = FileActions::with_null_streams()?;
    actions.dup2(reads.as_raw_fd(), CHILD_READS)?;
    actions.dup2(writes.as_raw_fd(), CHILD_WRITES)?;
    spawn_with(plan.exe, plan.args, &actions)
}

/// `exe` with `args` under `actions`, the host's environment and the
/// attributes that close every other descriptor and disclaim the child,
/// with the system's disclaim call.
fn spawn_with(exe: &CStr, args: &[&CStr], actions: &FileActions) -> io::Result<ChildProcess> {
    spawn_disclaimed_by(disclaim_call(), exe, args, actions)
}

/// As [`spawn_disclaimed_by`], with `/dev/null` on 0, 1 and 2 and nothing
/// else: for the tests, which hand in a stand-in for the disclaim call.
#[cfg(test)]
pub(crate) fn spawn_disclaimed_by_for_tests(
    disclaim: Option<Disclaim>,
    exe: &CStr,
    args: &[&CStr],
) -> io::Result<ChildProcess> {
    spawn_disclaimed_by(disclaim, exe, args, &FileActions::with_null_streams()?)
}

/// The spawn itself, with `disclaim` as the disclaim call (the system's
/// in the product, a stand-in in the tests). The attributes are made
/// first, so a disclaim call that is missing or refuses fails this before
/// any process is made.
fn spawn_disclaimed_by(
    disclaim: Option<Disclaim>,
    exe: &CStr,
    args: &[&CStr],
    actions: &FileActions,
) -> io::Result<ChildProcess> {
    let attributes = Attributes::closing_the_rest_disclaimed(disclaim)?;
    let mut argv: Vec<*mut c_char> = Vec::with_capacity(args.len() + 2);
    argv.push(exe.as_ptr().cast_mut());
    argv.extend(args.iter().map(|arg| arg.as_ptr().cast_mut()));
    argv.push(std::ptr::null_mut());
    let mut pid: pid_t = 0;
    // No attribute resets signals, so the child inherits the calling
    // thread's mask and every ignored signal. The mask is harmless only
    // while the threads that spawn (`garim-keeper` for a first open,
    // `garim-capture-ring` for a reopen) descend from the main thread
    // through std threads, none of which blocks a signal; a thread that
    // does would start a child that finds one of the nine fatal signals
    // blocked, refuses with 2, and fails the start. The one signal ignored
    // is the runtime's SIGPIPE, which the child's runtime ignores too;
    // handled signals (`harden`'s fatal ones) return to their defaults at
    // the exec.
    // SAFETY: `_NSGetEnviron` returns the process's environment pointer,
    // valid while no thread changes the environment; `argv` is a
    // null-terminated array of C strings that outlive the call; the
    // actions and attributes were initialised; `pid` is a valid
    // out-pointer.
    let code = unsafe {
        libc::posix_spawn(
            &mut pid,
            exe.as_ptr(),
            &actions.0,
            &attributes.0,
            argv.as_ptr(),
            *libc::_NSGetEnviron(),
        )
    };
    checked(code)?;
    record_spawn(pid);
    Ok(ChildProcess::new(pid, Arc::new(System)))
}

/// As [`spawn`], with nothing at [`CHILD_READS`] and [`CHILD_WRITES`]:
/// for the helper role that starts a capture child as any other program
/// could, sure that no descriptor of its own lands there.
#[cfg(feature = "helper")]
pub(crate) fn spawn_without_ends(exe: &CStr, args: &[&CStr]) -> io::Result<ChildProcess> {
    spawn_with(exe, args, &FileActions::with_null_streams()?)
}

/// Ends this process at once with `code`: no exit handlers, no buffers
/// flushed, no report.
pub(crate) fn exit_now(code: u8) -> ! {
    // SAFETY: `_exit` takes a number and does not return.
    unsafe { libc::_exit(i32::from(code)) }
}

#[cfg(not(any(test, feature = "helper")))]
fn record_spawn(_pid: pid_t) {}

#[cfg(not(any(test, feature = "helper")))]
fn record_reap(_pid: pid_t, _status: Option<i32>) {}

#[cfg(test)]
pub(crate) use watch::spawned_count;
#[cfg(any(test, feature = "helper"))]
pub(crate) use watch::{
    inheritable_null, open_descriptors, record_reap, record_spawn, still_there, wait_gone,
    wait_spawned, wait_status_of, wait_waitable,
};

/// What the tests and the helper's roles see of children: each spawn's
/// pid and each reap's status, in a slot with its own condition variable
/// (the exit event comes before the reap, so waiting for the event and
/// then reading would race), and the waits on other processes they need.
#[cfg(any(test, feature = "helper"))]
mod watch {
    use std::os::unix::process::ExitStatusExt;
    use std::process::ExitStatus;
    use std::sync::{Condvar, Mutex, PoisonError};
    use std::time::Duration;

    use libc::pid_t;

    use super::{Event, Registered, lock, register_exit_of};

    #[derive(Default)]
    struct Seen {
        spawned: Vec<pid_t>,
        reaped: Vec<(pid_t, Option<i32>)>,
    }

    static SEEN: Mutex<Seen> = Mutex::new(Seen {
        spawned: Vec::new(),
        reaped: Vec::new(),
    });
    static CHANGED: Condvar = Condvar::new();

    /// How many spawns this process has made.
    #[cfg(test)]
    pub(crate) fn spawned_count() -> usize {
        lock(&SEEN).spawned.len()
    }

    pub(crate) fn record_spawn(pid: pid_t) {
        lock(&SEEN).spawned.push(pid);
        CHANGED.notify_all();
    }

    pub(crate) fn record_reap(pid: pid_t, status: Option<i32>) {
        lock(&SEEN).reaped.push((pid, status));
        CHANGED.notify_all();
    }

    /// The status `pid` was reaped with, waiting at most `bound` for its
    /// reap; `None` past the bound or when the reap had no status.
    pub(crate) fn wait_status_of(pid: i32, bound: Duration) -> Option<ExitStatus> {
        let reaped = |seen: &Seen| seen.reaped.iter().find(|(p, _)| *p == pid).map(|r| r.1);
        let (seen, _) = CHANGED
            .wait_timeout_while(lock(&SEEN), bound, |seen| reaped(seen).is_none())
            .unwrap_or_else(PoisonError::into_inner);
        reaped(&seen).flatten().map(ExitStatus::from_raw)
    }

    /// The pid of the `n`-th spawn of this process (from 0), waiting at
    /// most `bound` for it.
    pub(crate) fn wait_spawned(n: usize, bound: Duration) -> Option<i32> {
        let (seen, _) = CHANGED
            .wait_timeout_while(lock(&SEEN), bound, |seen| seen.spawned.len() <= n)
            .unwrap_or_else(PoisonError::into_inner);
        seen.spawned.get(n).copied()
    }

    /// Whether `pid`, any process, is gone (dead or dying) within
    /// `bound`; signals and reaps nothing.
    pub(crate) fn wait_gone(pid: i32, bound: Duration) -> bool {
        match register_exit_of(pid) {
            Registered::Watching(mut wait) => wait(bound) == Event::Exited,
            Registered::Gone => true,
            Registered::Unavailable => false,
        }
    }

    /// Waits until this process's child `pid` can be reaped, without
    /// reaping it (`WNOWAIT`), so that the next non-blocking reap finds
    /// it. False when it is not such a child.
    pub(crate) fn wait_waitable(pid: i32) -> bool {
        loop {
            let mut info = std::mem::MaybeUninit::<libc::siginfo_t>::zeroed();
            let id = pid.unsigned_abs();
            // SAFETY: `info` is room for one `siginfo_t`; WNOWAIT leaves
            // the child unreaped for its owner.
            let got = unsafe {
                libc::waitid(
                    libc::P_PID,
                    id,
                    info.as_mut_ptr(),
                    libc::WEXITED | libc::WNOWAIT,
                )
            };
            if got == 0 {
                return true;
            }
            if super::errno() != libc::EINTR {
                return false;
            }
        }
    }

    /// `/dev/null` opened without close-on-exec: what a host could hold
    /// that a plain `exec` would hand on (a lock, a log), for the role
    /// that shows the spawn hands on nothing of the kind.
    pub(crate) fn inheritable_null() -> std::io::Result<std::os::fd::OwnedFd> {
        use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
        let file = std::fs::File::open("/dev/null")?;
        // Above the child's targets, where no file action of the spawn
        // would cover it.
        // SAFETY: duplicates a descriptor owned here; the copy is not
        // close-on-exec (`F_DUPFD` clears the flag).
        let copy = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_DUPFD, 10) };
        if copy < 0 {
            return Err(std::io::Error::last_os_error());
        }
        // SAFETY: `fcntl` returned a new descriptor nothing else owns.
        Ok(unsafe { OwnedFd::from_raw_fd(copy) })
    }

    /// Whether a process `pid` exists now: a signal of number zero, which
    /// checks and sends nothing. Never waits. It cannot tell a running
    /// process from one that exited and is not yet reaped: a zombie
    /// counts as there.
    pub(crate) fn still_there(pid: i32) -> bool {
        // SAFETY: signal zero delivers nothing; the call only checks that
        // the process exists and may be signalled.
        let found = unsafe { libc::kill(pid, 0) } == 0;
        found || super::errno() == libc::EPERM
    }

    /// The descriptors open in this process among 0 to 255.
    pub(crate) fn open_descriptors() -> Vec<i32> {
        // SAFETY: reads a descriptor's flags only; fails on a number
        // nothing is open on.
        (0..256)
            .filter(|fd| unsafe { libc::fcntl(*fd, libc::F_GETFD) } >= 0)
            .collect()
    }
}

/// Puts `fd` at the number `at`, which must be free in this process, and
/// closes the original: for the test that forces the child's ends onto
/// low numbers. Fails when `at` is open.
#[cfg(test)]
pub(crate) fn place_at(fd: OwnedFd, at: RawFd) -> io::Result<OwnedFd> {
    // SAFETY: reads a descriptor's flags only.
    if unsafe { libc::fcntl(at, libc::F_GETFD) } >= 0 {
        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
    }
    // SAFETY: `at` is free (checked above; one test per process), so the
    // duplicate replaces nothing another owner holds.
    if unsafe { libc::dup2(fd.as_raw_fd(), at) } != at {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `dup2` made `at` a new descriptor nothing else owns.
    Ok(unsafe { OwnedFd::from_raw_fd(at) })
}
