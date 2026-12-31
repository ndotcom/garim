// SPDX-License-Identifier: GPL-3.0-or-later
//! Whether the process on the other end of a meeting is this same build.
//!
//! The identity every peer must have is this process's designated
//! requirement AND its code-directory hash (`cdhash`). Chromium's "same as
//! me" is team and certificate type and skips ad-hoc code; Sparkle uses
//! anchor and team. Both would admit every other program of the team and
//! every other Garim version, and would not check ad-hoc development
//! builds; the code-directory hash is one no other build has, so the check
//! means the same for release, ad-hoc and linker-signed code. Host and
//! child run the same architecture slice of the same file, so the hash
//! this process reports is the one the `cdhash` clause compares.
//!
//! The peer is named only by the audit token of a message it sent
//! ([`crate::macos::mach::Received::sender`]): never by a process id, which
//! another program can come to hold.
//!
//! Every check passes `kSecCSNoNetworkAccess` (no revocation or
//! notarization lookup): only the updater may open a connection.

use std::ffi::c_void;
use std::fmt::Write as _;
use std::str::FromStr;

use core_foundation::base::{CFType, TCFType};
use core_foundation::data::CFData;
use core_foundation::dictionary::{CFDictionary, CFDictionaryRef};
use core_foundation::string::{CFString, CFStringRef};
use security_framework::os::macos::code_signing::{
    Flags, GuestAttributes, SecCode, SecRequirement,
};

use crate::macos::mach::AuditToken;

/// `kSecCSNoNetworkAccess` (`CSCommon.h`).
const NO_NETWORK_ACCESS: u32 = 1 << 29;

#[link(name = "Security", kind = "framework")]
unsafe extern "C" {
    static kSecCodeInfoUnique: CFStringRef;
    fn SecCodeCheckValidity(code: *const c_void, flags: u32, requirement: *const c_void) -> i32;
    fn SecCodeCopyStaticCode(
        code: *const c_void,
        flags: u32,
        static_code: *mut *const c_void,
    ) -> i32;
    fn SecCodeCopyDesignatedRequirement(
        code: *const c_void,
        flags: u32,
        requirement: *mut *const c_void,
    ) -> i32;
    fn SecRequirementCopyString(
        requirement: *const c_void,
        flags: u32,
        text: *mut CFStringRef,
    ) -> i32;
    fn SecCodeCopySigningInformation(
        code: *const c_void,
        flags: u32,
        information: *mut CFDictionaryRef,
    ) -> i32;
}

/// A refused or failed identity check: Security's status numbers only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum PeerError {
    /// This process's own identity could not be made: a call failed with
    /// this status. Nothing is opened then.
    #[error("own code identity unavailable: {0}")]
    Own(i32),
    /// This process's own identity could not be made: a call succeeded
    /// but gave no value. Nothing is opened then.
    #[error("own code identity incomplete")]
    OwnMissing,
    /// No running code answers to the token (the sender exited or
    /// replaced itself by `exec`).
    #[error("no such peer: {0}")]
    NoSuchPeer(i32),
    /// The sender runs code that is not this build.
    #[error("peer refused: {0}")]
    Refused(i32),
}

/// The requirement every peer must meet.
pub(crate) struct OwnIdentity {
    requirement: SecRequirement,
    #[cfg_attr(
        not(any(test, feature = "helper")),
        expect(dead_code, reason = "read by the capture helper's roles and the tests")
    )]
    code_hash_hex: String,
}

/// Zero is the only status that passes.
pub(crate) fn checked(status: i32, kind: fn(i32) -> PeerError) -> Result<(), PeerError> {
    if status == 0 {
        Ok(())
    } else {
        Err(kind(status))
    }
}

/// Takes ownership of a reference a `Copy` call returned, refusing null.
fn owned(raw: *const c_void) -> Result<CFType, PeerError> {
    if raw.is_null() {
        return Err(PeerError::OwnMissing);
    }
    // SAFETY: a non-null reference a Security `Copy` call returned, which
    // the caller owns (the create rule); released once, by `CFType`.
    Ok(unsafe { CFType::wrap_under_create_rule(raw) })
}

impl OwnIdentity {
    /// This process's designated requirement AND its code-directory hash.
    /// Fails with [`PeerError::Own`] when the running code does not check
    /// valid or any value is missing.
    pub(crate) fn of_this_process() -> Result<OwnIdentity, PeerError> {
        let code = SecCode::for_self(Flags::NONE).map_err(|e| PeerError::Own(e.code()))?;
        // Apple: signing information can be trusted only after a validity
        // check of the code (`SecCode.h`, `SecCodeCopySigningInformation`).
        // SAFETY: `code` is a live code object; a null requirement asks for
        // the code's own validity only.
        let status = unsafe {
            SecCodeCheckValidity(code.as_CFTypeRef(), NO_NETWORK_ACCESS, std::ptr::null())
        };
        checked(status, PeerError::Own)?;
        let mut raw = std::ptr::null();
        // SAFETY: `code` is live; `raw` is a valid out-pointer.
        let status = unsafe { SecCodeCopyStaticCode(code.as_CFTypeRef(), 0, &mut raw) };
        checked(status, PeerError::Own)?;
        let static_code = owned(raw)?;
        let designated = designated_requirement_text(&static_code)?;
        let code_hash_hex = hex(&unique_value(&static_code)?);
        let text = format!("({designated}) and cdhash H\"{code_hash_hex}\"");
        let requirement = SecRequirement::from_str(&text).map_err(|e| PeerError::Own(e.code()))?;
        Ok(OwnIdentity {
            requirement,
            code_hash_hex,
        })
    }

    /// Whether the process that sent the message carrying `sender` runs
    /// this same build. [`PeerError::NoSuchPeer`] when no running code has
    /// that token, [`PeerError::Refused`] when its code fails the
    /// requirement.
    pub(crate) fn admits(&self, sender: &AuditToken) -> Result<(), PeerError> {
        let bytes: Vec<u8> = sender
            .0
            .iter()
            .flat_map(|word| word.to_ne_bytes())
            .collect();
        let token = CFData::from_buffer(&bytes);
        let mut attributes = GuestAttributes::new();
        attributes.set_audit_token(token.as_concrete_TypeRef());
        let guest = SecCode::copy_guest_with_attribues(None, &attributes, Flags::NONE)
            .map_err(|e| PeerError::NoSuchPeer(e.code()))?;
        guest
            .check_validity(Flags::NO_NETWORK_ACCESS, &self.requirement)
            .map_err(|e| PeerError::Refused(e.code()))
    }

    /// This build's code-directory hash in lower-case hex.
    #[cfg_attr(
        not(any(test, feature = "helper")),
        expect(dead_code, reason = "used by the capture helper's roles and the tests")
    )]
    pub(crate) fn code_hash_hex(&self) -> &str {
        &self.code_hash_hex
    }

    /// The requirement as Security writes it back.
    #[cfg(test)]
    pub(crate) fn requirement_text(&self) -> Result<String, PeerError> {
        requirement_text(self.requirement.as_CFTypeRef())
    }
}

fn requirement_text(requirement: *const c_void) -> Result<String, PeerError> {
    let mut text: CFStringRef = std::ptr::null();
    // SAFETY: `requirement` is a live requirement object; `text` is a
    // valid out-pointer.
    let status = unsafe { SecRequirementCopyString(requirement, 0, &mut text) };
    checked(status, PeerError::Own)?;
    if text.is_null() {
        return Err(PeerError::OwnMissing);
    }
    // SAFETY: a non-null string the `Copy` call returned and we own.
    Ok(unsafe { CFString::wrap_under_create_rule(text) }.to_string())
}

fn designated_requirement_text(static_code: &CFType) -> Result<String, PeerError> {
    let mut raw = std::ptr::null();
    // SAFETY: `static_code` is a live static code object; `raw` is a valid
    // out-pointer.
    let status =
        unsafe { SecCodeCopyDesignatedRequirement(static_code.as_CFTypeRef(), 0, &mut raw) };
    checked(status, PeerError::Own)?;
    let requirement = owned(raw)?;
    requirement_text(requirement.as_CFTypeRef())
}

/// `kSecCodeInfoUnique`: the hash that identifies this code and no other.
fn unique_value(static_code: &CFType) -> Result<Vec<u8>, PeerError> {
    let mut raw: CFDictionaryRef = std::ptr::null();
    // SAFETY: `static_code` is live; `raw` is a valid out-pointer; default
    // flags give the generic values, the unique one among them.
    let status = unsafe { SecCodeCopySigningInformation(static_code.as_CFTypeRef(), 0, &mut raw) };
    checked(status, PeerError::Own)?;
    if raw.is_null() {
        return Err(PeerError::OwnMissing);
    }
    // SAFETY: a non-null dictionary the `Copy` call returned and we own.
    let information: CFDictionary = unsafe { CFDictionary::wrap_under_create_rule(raw) };
    // SAFETY: a constant string of the Security framework, valid for the
    // life of the process.
    let key = unsafe { kSecCodeInfoUnique };
    let value = information
        .find(key.cast::<c_void>())
        .ok_or(PeerError::OwnMissing)?;
    // SAFETY: a value held by `information`, alive while it is; retained
    // by the get rule.
    let value = unsafe { CFType::wrap_under_get_rule(*value) };
    let data = value.downcast::<CFData>().ok_or(PeerError::OwnMissing)?;
    Ok(data.bytes().to_vec())
}

/// Lower-case hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}
