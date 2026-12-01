// SPDX-License-Identifier: GPL-3.0-or-later
//! The three named objects of ADR-0021, their names and their security
//! descriptors, created together or not at all.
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

use super::layout::{
    FRAMES_NAME, FRAMES_SECTION_SIZE, READERS_NAME, READERS_SECTION_SIZE, WAKE_NAME,
};
use super::sys::{self, Created, FramesView, Handle, SysError, TableView};

/// The three objects' names as NUL-terminated wide strings, built once.
#[derive(Debug)]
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

    #[cfg(test)]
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
/// the user the transport runs as. No `Debug`: they hold the user's SID.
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
    /// One of the names is held by another object.
    Taken,
    /// A system call failed.
    System(SysError),
}

impl From<SysError> for CreateError {
    fn from(error: SysError) -> Self {
        CreateError::System(error)
    }
}

/// The three objects, created, with `Frames` and `Readers` mapped for
/// writing through their creating handles.
#[derive(Debug)]
pub(super) struct Objects {
    pub(super) frames: Handle,
    pub(super) frames_view: FramesView,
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

impl Objects {
    /// Creates `Frames`, `Readers` and `Wake`, in that order, and maps the
    /// two sections. A held name or a failure at any step drops what was
    /// made and returns `Taken` or `System`.
    pub(super) fn create(names: &Names, descriptors: &Descriptors) -> Result<Objects, CreateError> {
        let frames = made(sys::create_section(
            &names.frames,
            FRAMES_SECTION_SIZE,
            &descriptors.frames,
        )?)?;
        let readers = made(sys::create_section(
            &names.readers,
            READERS_SECTION_SIZE,
            &descriptors.readers,
        )?)?;
        let wake = made(sys::create_event(&names.wake, &descriptors.wake)?)?;
        let frames_view = sys::map_frames(&frames)?;
        let table = sys::map_table(&readers)?;
        Ok(Objects {
            frames,
            frames_view,
            readers,
            table,
            wake,
        })
    }
}
