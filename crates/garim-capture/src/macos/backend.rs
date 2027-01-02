// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's backend on macOS (ADR-0032): the host's start of
//! a child over two pipes, a Mach memory entry and the rendezvous, and
//! the child's side from its two inherited descriptors to the neutral
//! loop. The system calls are `pipe`'s, `spawn`'s and `mach`'s; the
//! child's checks and its take of its inherited descriptors are the
//! entry's (`enter`), which hands [`serve`] the ends it took.
//!
//! The host writes the ring's header into the memory before the child
//! exists. The child's 16-byte spawn value goes raw on the host's pipe
//! before any record (the neutral decoder never sees it); the child reads
//! exactly 16 bytes, so no byte of the first record is taken with them.
//!
//! Bounds: the host's start waits only in the rendezvous, at most
//! [`START_BOUND`], and ends within one look when it is no longer wanted
//! or its child has exited; the child's phase before the neutral loop waits at
//! most [`VALUE_BOUND`] for the value and two [`JOIN_PATIENCE`] waits in
//! its `join`, and ends at once, in the ordinary cases, when its host is
//! gone (end of file on the pipe; the kernel's send-once notice). The
//! camera cannot be opened before the neutral loop's channel thread
//! exists, which from then on ends the process at the channel's end.

use std::ffi::{CStr, CString};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use garim_core::FrameSize;

use crate::capture::{Capture, DeviceId, WhenGone};
use crate::capture_process;
use crate::macos::mach::{Mapping, MemoryEntry};
use crate::macos::peer::OwnIdentity;
use crate::macos::pipe::{self, FrameNotify, PipeReceiver, PipeSender, PipeWake};
use crate::macos::policy::MacPolicy;
use crate::macos::rendezvous::{Endpoint, Patience, SpawnValue, join};
use crate::macos::spawn::{SpawnPlan, exit_now, spawn};
use crate::process::child::{
    ChildSide, EXIT_CHANNEL_ENDED, EXIT_REFUSED, Ender, Exit, StateSink, run_until,
};
use crate::process::policy::ReopenPolicy;
use crate::process::ring::words_for;
use crate::process::seams::{
    Backend, Exited, PeerGone, Put, Receiver, Region, Sender, StartError, Started, Wake,
};

/// The longest a host's start waits: the rendezvous's whole patience.
/// Firefox gives its child's check-in the same 10 s
/// (`GeckoChildProcessHost.cpp`); a healthy child joins within tens of
/// milliseconds.
pub(crate) const START_BOUND: Duration = Duration::from_secs(10);

/// The product's patience of the host's rendezvous: [`START_BOUND`] in
/// all, as 100 looks of 100 ms (the host's `TURN`, the look of the open's
/// own wait). Before each look the start asks whether it is still wanted
/// and whether its child has exited, so either ends it within one look. A
/// stranger's message still costs one look: 100 of them spend the
/// patience.
pub(crate) const START_PATIENCE: Patience = Patience {
    each: Duration::from_millis(100),
    messages: 100,
};

// The patience is the bound the start states: checked when compiled.
const _: () = assert!(
    START_PATIENCE.each.as_millis() * START_PATIENCE.messages as u128 == START_BOUND.as_millis()
);

/// How long a capture child's own open may take: the host's wait from its
/// ask to the child's `Opened`. In process `startRunning` has no bound; a
/// capture process exists so that no camera call can hold the host
/// without end. 10 s, as the Windows open's own bound and as Chromium's
/// `kCaptureStartTimeout` (Blink's `video_capture_impl.h`: the renderer's
/// timer from its start request to "started"; `video_capture_service_impl.cc`
/// launches the capture service with no timer of its own, so the launch
/// falls inside those 10 s). Firefox (`video_capture_avfoundation.mm`
/// waits on a monitor with no deadline), OBS (`OBSAVCapture.m`:
/// `startRunning` on its session queue, no timer) and WebKit
/// (`AVVideoCaptureSource.mm`: `startRunning` with no deadline) wait
/// without one. Garim allows the meeting its own [`START_BOUND`] besides.
pub(crate) const OPEN_BOUND: Duration = Duration::from_secs(10);

/// The host's ready bound. On macOS the child's coming-up (the loader,
/// the hardening, the entry's checks, the meeting and both validations)
/// is waited for inside `start`, by [`START_BOUND`]; what is left for this
/// wait is the open itself. So the start allowance plus the open's bound,
/// which is one constant on Windows, is [`START_BOUND`] and then this.
pub(crate) const READY_BOUND: Duration = OPEN_BOUND;

/// The longest the child waits for its spawn value.
pub(crate) const VALUE_BOUND: Duration = Duration::from_secs(5);

/// The child's patience in its `join`: one request, one answer.
pub(crate) const JOIN_PATIENCE: Patience = Patience {
    each: Duration::from_secs(5),
    messages: 1,
};

/// The shared memory as one process maps it.
pub struct MacRegion {
    mapping: Mapping,
    words: usize,
}

impl MacRegion {
    /// The host's: exactly the ring's `words`, `None` when the mapping is
    /// shorter.
    fn exactly(mapping: Mapping, words: usize) -> Option<MacRegion> {
        (words <= mapping.words().len()).then_some(MacRegion { mapping, words })
    }

    /// The child's: the whole mapping (whole pages, so at least the ring);
    /// the ring's writer refuses one too short for the size asked.
    fn whole(mapping: Mapping) -> MacRegion {
        let words = mapping.words().len();
        MacRegion { mapping, words }
    }
}

impl Region for MacRegion {
    fn words(&self) -> &[AtomicU64] {
        self.mapping.words().get(..self.words).unwrap_or_default()
    }
}

/// Makes the reopen policy for one camera.
pub(crate) type PolicyMaker =
    Box<dyn Fn(&DeviceId, WhenGone) -> Box<dyn ReopenPolicy> + Send + Sync>;

/// Where a start reads the child's executable from: asked at every start,
/// `None` when it cannot be read.
pub(crate) type ExeSource = Box<dyn Fn() -> Option<CString> + Send + Sync>;

/// The running executable's path as the system gives it, `None` when it
/// cannot be read or holds a NUL. Read at every start, as the Windows
/// backend reads it, so no constructor can fail on it. A path read later
/// names the same file or one put in its place; a start of a replaced
/// file fails closed, on the host's own validity check or at the meeting,
/// where each side demands its own code hash of the other.
fn current_exe() -> Option<CString> {
    let path = std::env::current_exe().ok()?;
    CString::new(path.into_os_string().into_vec()).ok()
}

/// The capture process's backend on macOS: starts capture children of one
/// executable.
pub struct MacBackend {
    exe: ExeSource,
    /// The child's arguments before the one that carries the endpoint's
    /// name.
    leading: Vec<CString>,
    /// What that argument holds before the name.
    prefix: String,
    policy: PolicyMaker,
    patience: Patience,
}

impl MacBackend {
    /// Children of `exe` with the arguments [`child_arguments`] makes of
    /// `leading`, `prefix` and the endpoint's name (the product passes no
    /// leading argument and `capture_process::ARGUMENT`), met with
    /// `patience` (the product's is [`START_PATIENCE`]), whose cameras'
    /// reopen policies `policy` makes. A `prefix` with a NUL fails every
    /// start before anything is spawned.
    #[cfg_attr(
        not(feature = "helper"),
        expect(
            dead_code,
            reason = "only the capture helper's roles start children of a fixed path"
        )
    )]
    pub(crate) fn new(
        exe: CString,
        leading: Vec<CString>,
        prefix: &str,
        policy: PolicyMaker,
        patience: Patience,
    ) -> MacBackend {
        let exe: ExeSource = Box::new(move || Some(exe.clone()));
        MacBackend::from_source(exe, leading, prefix, policy, patience)
    }

    /// As [`MacBackend::new`], with the executable asked of `exe` at every
    /// start; a `None` fails that start before anything is made.
    pub(crate) fn from_source(
        exe: ExeSource,
        leading: Vec<CString>,
        prefix: &str,
        policy: PolicyMaker,
        patience: Patience,
    ) -> MacBackend {
        MacBackend {
            exe,
            leading,
            prefix: prefix.to_owned(),
            policy,
            patience,
        }
    }

    /// The product's backend: children of the running executable, with no
    /// leading argument and `capture_process::ARGUMENT`, met with
    /// [`START_PATIENCE`], each camera under [`MacPolicy`]. Reads nothing.
    pub(crate) fn product() -> MacBackend {
        let policy: PolicyMaker = Box::new(|device: &DeviceId, when_gone: WhenGone| {
            Box::new(MacPolicy::new(device, when_gone)) as Box<dyn ReopenPolicy>
        });
        MacBackend::from_source(
            Box::new(current_exe),
            Vec::new(),
            capture_process::ARGUMENT,
            policy,
            START_PATIENCE,
        )
    }

    /// Its leading arguments, for the test that pins the product's.
    #[cfg(test)]
    pub(crate) fn leading(&self) -> &[CString] {
        &self.leading
    }

    /// Its prefix, for the test that pins the product's.
    #[cfg(test)]
    pub(crate) fn prefix(&self) -> &str {
        &self.prefix
    }

    /// Its patience, for the test that pins the product's.
    #[cfg(test)]
    pub(crate) fn patience(&self) -> Patience {
        self.patience
    }

    /// The region for `size`, its header written by `init`.
    fn region(
        size: FrameSize,
        init: &dyn Fn(&[AtomicU64]),
    ) -> Result<(MacRegion, MemoryEntry), StartError> {
        let words = words_for(size).ok_or(StartError)?;
        let entry =
            MemoryEntry::new(words.checked_mul(8).ok_or(StartError)?).map_err(|_| StartError)?;
        let mapping = entry.map().map_err(|_| StartError)?;
        let region = MacRegion::exactly(mapping, words).ok_or(StartError)?;
        init(region.words());
        Ok((region, entry))
    }
}

impl Backend for MacBackend {
    type Region = MacRegion;
    type Sender = PipeSender;
    type Receiver = PipeReceiver;
    type Wake = PipeWake;

    /// Waits at most [`START_BOUND`] (the patience given), in the
    /// rendezvous only. The executable is asked first: when it cannot be
    /// read nothing is made. `still` is asked before every look of the
    /// meeting, then whether the child has exited: a start no longer
    /// wanted, or whose child is gone, ends within one look (the
    /// patience's `each`). Any failure after the spawn terminates the
    /// child, which is then reaped by a thread of its own when dropped, or
    /// was already reaped by the look that found it gone.
    fn start(
        &self,
        size: FrameSize,
        init: &dyn Fn(&[AtomicU64]),
        still: &dyn Fn() -> bool,
    ) -> Result<Started<Self>, StartError> {
        let exe = (self.exe)().ok_or(StartError)?;
        let (region, entry) = MacBackend::region(size, init)?;
        // Made for each start: Security's requirement object is not
        // `Send`, so a backend shared between threads cannot keep it.
        // Making it was measured at 2 to 42 ms on the development Mac
        // (the rendezvous's own measurement).
        let own = OwnIdentity::of_this_process().map_err(|_| StartError)?;
        let endpoint = Endpoint::open().map_err(|_| StartError)?;
        let value = SpawnValue::fresh().map_err(|_| StartError)?;
        let (mut sender, child_read) = pipe::to_child().map_err(|_| StartError)?;
        let (child_write, receiver, wake) = pipe::from_child().map_err(|_| StartError)?;
        let arguments =
            child_arguments(&self.leading, &self.prefix, endpoint.name()).ok_or(StartError)?;
        let child = {
            let args: Vec<&CStr> = arguments.iter().map(CString::as_c_str).collect();
            let plan = SpawnPlan {
                exe: &exe,
                args: &args,
                to_child: child_read.as_raw_fd(),
                from_child: child_write.as_raw_fd(),
            };
            spawn(&plan).map_err(|_| StartError)?
        };
        // The host must not hold the child's ends: it would never see the
        // child's end of file.
        drop((child_read, child_write));
        // Asked before every receive of the meeting: the start is still
        // wanted and the child has not exited (a child that is gone will
        // never ask). As Chromium's capture launcher fails a launch at once
        // when the service's connection is lost while it waits
        // (`service_video_capture_device_launcher.cc`,
        // `OnConnectionLostWhileWaitingForCallback`, chromium/src 65f1ec4b),
        // and systemd fails a notify service at once when its main process
        // exits before it is ready (`src/core/service.c`, systemd d8a261f8).
        let go_on = || still() && !child.has_exited();
        let met = sender.put(value.bytes()) == Put::Done
            && endpoint
                .admit(&own, &value, &entry, self.patience, &go_on)
                .is_ok();
        if !met {
            child.terminate();
            return Err(StartError);
        }
        Ok(Started {
            region: Arc::new(region),
            sender,
            receiver,
            wake,
            child: Arc::new(child),
        })
    }

    fn policy(&self, device: &DeviceId, when_gone: WhenGone) -> Box<dyn ReopenPolicy> {
        (self.policy)(device, when_gone)
    }

    /// This backend owns no log code yet.
    fn log_line(&self, _code: u16) -> Option<&'static str> {
        None
    }
}

/// The child's arguments after its executable: the leading ones, then ONE
/// argument, `prefix` directly followed by `name`. `None` when `prefix`
/// holds a NUL.
pub(crate) fn child_arguments(
    leading: &[CString],
    prefix: &str,
    name: &CStr,
) -> Option<Vec<CString>> {
    let mut joined = prefix.as_bytes().to_vec();
    joined.extend_from_slice(name.to_bytes());
    let last = CString::new(joined).ok()?;
    Some(leading.iter().cloned().chain([last]).collect())
}

/// Reads exactly the 16 bytes of the spawn value, at most
/// [`VALUE_BOUND`] in all. The exit code on failure: 1 at the end of the
/// pipe (the host is gone; what came is never parsed), 2 past the bound.
pub(crate) fn read_spawn_value(
    receiver: &mut PipeReceiver,
    wake: &mut PipeWake,
) -> Result<SpawnValue, u8> {
    let mut bytes = [0u8; 16];
    let mut filled = 0;
    let deadline = Instant::now() + VALUE_BOUND;
    while filled < bytes.len() {
        let rest = bytes.get_mut(filled..).unwrap_or_default();
        match receiver.take(rest) {
            Err(PeerGone) => return Err(EXIT_CHANNEL_ENDED),
            Ok(0) => {}
            Ok(n) => {
                filled += n;
                continue;
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(EXIT_REFUSED);
        }
        // Whatever ended the wait, the next `take` says what is there.
        wake.wait(left);
    }
    Ok(SpawnValue::from_bytes(bytes))
}

/// The child's memory, from a host of this build only.
fn joined_region(name: &CStr, value: &SpawnValue) -> Option<MacRegion> {
    let own = OwnIdentity::of_this_process().ok()?;
    let entry = join(name, value, &own, JOIN_PATIENCE).ok()?;
    entry.map().ok().map(MacRegion::whole)
}

/// The child: from the ends its entry took to the neutral loop and
/// `exit_now`; never returns. Its entry has checked the hardening and the
/// token and taken the inherited ends, so the loop runs as hardened.
/// Exits 1 when its host is gone before the value came; 2 past the
/// value's bound, or when the rendezvous or the mapping fails. Then the
/// neutral loop's own codes. `make` builds the camera's system from the
/// child side's state sink, on this thread, just before the neutral loop;
/// nothing of the system is called before it. Runs on the thread its
/// caller chooses.
pub(crate) fn serve<S: Capture>(
    make: impl FnOnce(StateSink) -> S,
    ends: (PipeSender, PipeReceiver, PipeWake),
    name: &CStr,
) -> ! {
    let (sender, mut receiver, mut wake) = ends;
    let value = match read_spawn_value(&mut receiver, &mut wake) {
        Ok(value) => value,
        Err(code) => exit_now(code),
    };
    let Some(region) = joined_region(name, &value) else {
        exit_now(EXIT_REFUSED)
    };
    let sender = Arc::new(Mutex::new(sender));
    let exit: Exit = Arc::new(|code| exit_now(code));
    let ender = Ender::new(exit);
    let notify = FrameNotify::new(Arc::clone(&sender), ender.clone());
    let side = ChildSide::new(Arc::new(region), sender, receiver, wake, notify, ender);
    let system = make(side.states());
    exit_now(run_until(&system, side, true))
}
