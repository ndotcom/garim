// SPDX-License-Identifier: GPL-3.0-or-later
//! The three named objects of ADR-0021, their names and their security
//! descriptors. Two owners create them (ADR-0021, amendment of
//! 2026-12-02): the transport `Frames` alone, at each start
//! ([`FramesObject`]); the reader watch `Readers` and `Wake` together or
//! not at all, once for the life of the process ([`TableObjects`]).
//! Beside them, the mark of a started transport ([`TransportMark`]):
//! under which names a `SectionCamera` of this process is started (holds
//! `Frames`), read by the reader watch.
//!
//! Each descriptor is one SDDL string, as Microsoft's low-integrity sample
//! builds its label ("Designing Applications to Run at a Low Integrity
//! Level": `S:(ML;;NW;;;LW)`) and Chromium's `SecurityDescriptor::FromSddl`
//! (`base/win/security_descriptor.cc` L264-273 at `0fd67798`) does. Masks
//! are hexadecimal, which Microsoft's SDDL reference allows ("ACE strings":
//! "a hexadecimal string representation of the access rights"), because
//! the section object's generic mapping is not documented. Every entry for
//! the user grants `READ_CONTROL` explicitly: an owner-rights entry removes
//! the owner's implicit one (Microsoft, well-known SIDs, S-1-3-4), and the
//! filter's owner-and-label check needs it. `D:P` protects the DACL, as
//! Looking Glass sets `SE_DACL_PROTECTED` (`idd/LGIddHelper/main.cpp`
//! L1121-1126 at `1b485305`). The label is medium with no-write-up; a host
//! may label lower than itself without a privilege (Microsoft, "Windows
//! Integrity Mechanism Design").

use std::sync::{Mutex, PoisonError, TryLockError};

use super::layout::{
    FRAMES_NAME, FRAMES_SECTION_SIZE, READERS_NAME, READERS_SECTION_SIZE, WAKE_NAME,
};
use super::sys::{self, Created, FramesView, Handle, SysError, TableView};

/// The three objects' names as NUL-terminated wide strings, built once;
/// each owner creates only its own. Equal when all three names are equal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Names {
    frames: Vec<u16>,
    readers: Vec<u16>,
    wake: Vec<u16>,
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

impl Names {
    /// The product's names, which the filter opens.
    pub(super) fn product() -> Names {
        Names {
            frames: wide(FRAMES_NAME),
            readers: wide(READERS_NAME),
            wake: wide(WAKE_NAME),
        }
    }

    /// The product's names with `.tag` appended, so tests and benchmarks
    /// run beside a real host and beside each other.
    #[cfg(any(test, feature = "fake"))]
    pub(super) fn tagged(tag: &str) -> Names {
        Names {
            frames: wide(&format!("{FRAMES_NAME}.{tag}")),
            readers: wide(&format!("{READERS_NAME}.{tag}")),
            wake: wide(&format!("{WAKE_NAME}.{tag}")),
        }
    }

    /// The `Frames` name, which the reader watch looks at.
    pub(super) fn frames(&self) -> &[u16] {
        &self.frames
    }

    #[cfg(test)]
    pub(super) fn readers(&self) -> &[u16] {
        &self.readers
    }

    #[cfg(test)]
    pub(super) fn wake(&self) -> &[u16] {
        &self.wake
    }
}

/// The names of every started transport of this process, once per
/// transport. Locked when a transport starts or stops and once per scan
/// that found a record; tried without waiting by the watch's `readers()`
/// for a withheld count ([`transport_started_now`]); never held across a
/// system call. The list is only pushed to and removed from, so a panic
/// cannot leave it half changed, and a poisoned lock is used as it is.
static LIVE: Mutex<Vec<Names>> = Mutex::new(Vec::new());

/// Marks a transport of `names` as started (holding `Frames`) in this
/// process. A field of the transport's session, made only after the
/// start's check found the filter registered (or this transport does not
/// check) and `Frames` was created, and dropped when the session ends:
/// while it stands the reader watch of those names does not ask for the
/// filter's registration, because a filter unregistered while the host
/// feeds is noticed at its next start (ADR-0021), nor does it look at
/// whether the `Frames` name exists, since that `Frames` is the
/// transport's own. A transport that is not started (the filter absent,
/// its registration unreadable, `Frames` held by another program) has no
/// mark, so the watch asks and looks.
#[derive(Debug)]
pub(super) struct TransportMark {
    names: Names,
}

impl TransportMark {
    pub(super) fn new(names: &Names) -> TransportMark {
        live().push(names.clone());
        TransportMark {
            names: names.clone(),
        }
    }
}

impl Drop for TransportMark {
    /// Removes one entry of its names: two transports of the same names
    /// keep the mark until both are dropped.
    fn drop(&mut self) {
        let mut live = live();
        if let Some(at) = live.iter().position(|names| *names == self.names) {
            live.swap_remove(at);
        }
    }
}

fn live() -> std::sync::MutexGuard<'static, Vec<Names>> {
    LIVE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a transport of `names` is started (holds `Frames`) in this
/// process.
pub(super) fn transport_started(names: &Names) -> bool {
    live().contains(names)
}

/// As [`transport_started`], without waiting: a lock another thread holds
/// at this instant reads as not started, so a caller that must not block
/// fails closed.
pub(super) fn transport_started_now(names: &Names) -> bool {
    match LIVE.try_lock() {
        Ok(live) => live.contains(names),
        Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner().contains(names),
        Err(TryLockError::WouldBlock) => false,
    }
}

/// The marks' lock, held by a test to find what waits for it.
#[cfg(test)]
pub(super) fn hold_marks() -> std::sync::MutexGuard<'static, Vec<Names>> {
    live()
}

/// `Frames`: `READ_CONTROL | SECTION_MAP_READ | SECTION_QUERY` for the
/// user, SYSTEM and the owner's rights (ADR-0021: read only; the host
/// writes through the handle that created it).
pub(super) fn frames_sddl(user: &str) -> String {
    format!(
        "O:{user}D:P(A;;0x00020005;;;{user})(A;;0x00020005;;;SY)(A;;0x00020005;;;OW)S:(ML;;NW;;;ME)"
    )
}

/// `Readers`: the same and `SECTION_MAP_WRITE`, for the user, SYSTEM and
/// the owner's rights. The owner-rights entry takes away the owner's
/// implicit `WRITE_DAC`, so no process of the user can rewrite the access
/// list and let others in.
pub(super) fn readers_sddl(user: &str) -> String {
    format!(
        "O:{user}D:P(A;;0x00020007;;;{user})(A;;0x00020007;;;SY)(A;;0x00020007;;;OW)S:(ML;;NW;;;ME)"
    )
}

/// `Wake`: `READ_CONTROL | EVENT_MODIFY_STATE` for the user, SYSTEM and
/// the owner's rights (as on `Readers`); a reader sets it and never waits
/// on it, the host waits through its creating handle.
pub(super) fn wake_sddl(user: &str) -> String {
    format!(
        "O:{user}D:P(A;;0x00020002;;;{user})(A;;0x00020002;;;SY)(A;;0x00020002;;;OW)S:(ML;;NW;;;ME)"
    )
}

/// The three descriptors as NUL-terminated wide strings, built once for
/// the user the host runs as. No `Debug`: they hold the user's SID.
pub(super) struct Descriptors {
    frames: Vec<u16>,
    readers: Vec<u16>,
    wake: Vec<u16>,
}

impl Descriptors {
    pub(super) fn for_user(user: &str) -> Descriptors {
        Descriptors {
            frames: wide(&frames_sddl(user)),
            readers: wide(&readers_sddl(user)),
            wake: wide(&wake_sddl(user)),
        }
    }
}

/// Why the objects could not be made.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum CreateError {
    /// A name is held by another object.
    Taken,
    /// A system call failed.
    System(SysError),
}

impl From<SysError> for CreateError {
    fn from(error: SysError) -> Self {
        CreateError::System(error)
    }
}

/// `Frames`, created and mapped for writing through its creating handle.
#[derive(Debug)]
pub(super) struct FramesObject {
    pub(super) frames: Handle,
    pub(super) view: FramesView,
}

/// `Readers` and `Wake`, created, with `Readers` mapped for writing
/// through its creating handle.
#[derive(Debug)]
pub(super) struct TableObjects {
    /// Kept open beside its view for the watch's life; only the tests read
    /// it (its descriptor).
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "held open, read only by the tests")
    )]
    pub(super) readers: Handle,
    pub(super) table: TableView,
    pub(super) wake: Handle,
}

fn made(created: Created) -> Result<Handle, CreateError> {
    match created {
        Created::New(handle) => Ok(handle),
        Created::Exists => Err(CreateError::Taken),
    }
}

impl FramesObject {
    /// Creates `Frames` and maps it. A held name or a failed call drops
    /// what was made and returns `Taken` or `System`.
    pub(super) fn create(
        names: &Names,
        descriptors: &Descriptors,
    ) -> Result<FramesObject, CreateError> {
        let frames = made(sys::create_section(
            &names.frames,
            FRAMES_SECTION_SIZE,
            &descriptors.frames,
        )?)?;
        let view = sys::map_frames(&frames)?;
        Ok(FramesObject { frames, view })
    }
}

impl TableObjects {
    /// Creates `Readers`, then `Wake`, and maps the table. A held name or
    /// a failure at any step drops what was made (a `Readers` just created
    /// is closed when `Wake` is taken) and returns `Taken` or `System`.
    pub(super) fn create(
        names: &Names,
        descriptors: &Descriptors,
    ) -> Result<TableObjects, CreateError> {
        let readers = made(sys::create_section(
            &names.readers,
            READERS_SECTION_SIZE,
            &descriptors.readers,
        )?)?;
        let wake = made(sys::create_event(&names.wake, &descriptors.wake)?)?;
        let table = sys::map_table(&readers)?;
        Ok(TableObjects {
            readers,
            table,
            wake,
        })
    }
}
