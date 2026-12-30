// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture process's backend on macOS (ADR-0032): the host's start of
//! a child over two pipes, a Mach memory entry and the rendezvous, and
//! the child's side from its two inherited descriptors to the neutral
//! loop. The system calls are `pipe`'s, `spawn`'s and `mach`'s; the one
//! block here that needs the caller's promise is the child's take of its
//! inherited descriptors.
//!
//! The host writes the ring's header into the memory before the child
//! exists. The child's 16-byte spawn value goes raw on the host's pipe
//! before any record (the neutral decoder never sees it); the child reads
//! exactly 16 bytes, so no byte of the first record is taken with them.
//!
//! Bounds: the host's start waits only in the rendezvous, at most
//! [`START_BOUND`]; the child's phase before the neutral loop waits at
//! most [`VALUE_BOUND`] for the value and two [`JOIN_PATIENCE`] waits in
//! its `join`, and ends at once, in the ordinary cases, when its host is
//! gone (end of file on the pipe; the kernel's send-once notice). The
//! camera cannot be opened before the neutral loop's channel thread
//! exists, which from then on ends the process at the channel's end.

#![cfg_attr(
    not(any(test, feature = "helper")),
    expect(
        dead_code,
        reason = "called by the capture mode, which a later change adds"
    )
)]

use std::ffi::{CStr, CString};
use std::os::fd::AsRawFd;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use garim_core::FrameSize;

use crate::capture::{Capture, DeviceId, WhenGone};
use crate::macos::mach::{Mapping, MemoryEntry};
use crate::macos::peer::OwnIdentity;
use crate::macos::pipe::{self, FrameNotify, PipeReceiver, PipeSender, PipeWake};
use crate::macos::rendezvous::{Endpoint, Patience, SpawnValue, join};
use crate::macos::spawn::{SpawnPlan, exit_now, spawn};
use crate::process::child::{ChildSide, EXIT_CHANNEL_ENDED, EXIT_REFUSED, Ender, Exit, run_until};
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
/// all.
pub(crate) const START_PATIENCE: Patience = Patience {
    each: Duration::from_millis(2500),
    messages: 4,
};

// The patience is the bound the start states: checked when compiled.
const _: () = assert!(
    START_PATIENCE.each.as_millis() * START_PATIENCE.messages as u128 == START_BOUND.as_millis()
);

/// The longest the child waits for its spawn value.
pub(crate) const VALUE_BOUND: Duration = Duration::from_secs(5);

/// The child's patience in its `join`: one request, one answer.
pub(crate) const JOIN_PATIENCE: Patience = Patience {
    each: Duration::from_secs(5),
    messages: 1,
};

/// The shared memory as one process maps it.
pub(crate) struct MacRegion {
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

/// Starts capture children of one executable.
pub(crate) struct MacBackend {
    exe: CString,
    /// The child's arguments before the endpoint's name.
    leading: Vec<CString>,
    policy: PolicyMaker,
    patience: Patience,
}

impl MacBackend {
    /// Children of `exe` with `leading` and then the endpoint's name as
    /// arguments, met with `patience` (the product's is
    /// [`START_PATIENCE`]), whose cameras' reopen policies `policy` makes.
    pub(crate) fn new(
        exe: CString,
        leading: Vec<CString>,
        policy: PolicyMaker,
        patience: Patience,
    ) -> MacBackend {
        MacBackend {
            exe,
            leading,
            policy,
            patience,
        }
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
    /// rendezvous only. Any failure after the spawn terminates the child;
    /// dropping it reaps it.
    fn start(
        &self,
        size: FrameSize,
        init: &dyn Fn(&[AtomicU64]),
    ) -> Result<Started<Self>, StartError> {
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
        let child = {
            let mut args: Vec<&CStr> = self.leading.iter().map(CString::as_c_str).collect();
            args.push(endpoint.name());
            let plan = SpawnPlan {
                exe: &self.exe,
                args: &args,
                to_child: child_read.as_raw_fd(),
                from_child: child_write.as_raw_fd(),
            };
            spawn(&plan).map_err(|_| StartError)?
        };
        // The host must not hold the child's ends: it would never see the
        // child's end of file.
        drop((child_read, child_write));
        let met = sender.put(value.bytes()) == Put::Done
            && endpoint.admit(&own, &value, &entry, self.patience).is_ok();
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

/// The child: from its two inherited descriptors to the neutral loop and
/// `exit_now`; never returns. Exits 2 when not hardened (before any
/// descriptor is read), when it was handed no pipes (a start by a program
/// that is not Garim's host), past the value's bound, or when the
/// rendezvous or the mapping fails; 1 when its host is gone before the
/// value came. Then the neutral loop's own codes. Runs on the thread its
/// caller chooses.
pub(crate) fn serve<S: Capture>(system: &S, hardened: bool, name: &CStr) -> ! {
    if !hardened {
        exit_now(EXIT_REFUSED)
    }
    // SAFETY: `serve` is the capture child's entry and this is its first
    // use of descriptors 3 and 4, which its starter handed it; nothing
    // else in the process owns them.
    let inherited = unsafe { pipe::from_inherited() };
    let Ok((sender, mut receiver, mut wake)) = inherited else {
        exit_now(EXIT_REFUSED)
    };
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
    exit_now(run_until(system, side, hardened))
}
