// SPDX-License-Identifier: GPL-3.0-or-later
//! The opt-in update check (ADR-0026).

use std::time::{Duration, Instant};

use minisign_verify::PublicKey;
use ureq::http::Uri;

use manifest::{ReadError, Verdict};

mod fetch;
mod manifest;
mod redirect;
mod version;

#[cfg(test)]
mod tests;

/// Why a check gave no answer. A kind only: never an address, a body or a
/// server's words.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
    /// No connection: the name did not resolve, or the connection failed or broke.
    Connect,
    /// The TLS handshake or the certificate check failed.
    Tls,
    /// The whole check took longer than its one deadline.
    Timeout,
    /// The server answered with a status other than 200 or a redirect.
    Status,
    /// A redirect went somewhere the check does not follow, or too many came.
    Redirect,
    /// The body was longer than the format allows.
    TooLong,
    /// The body or the signed manifest is not in the expected form.
    Malformed,
    /// No compiled-in key verified the signature.
    Signature,
    /// The manifest's `format` is not one this version reads.
    Format,
    /// The manifest asks for a newer reader than this version.
    TooOldToRead,
    /// The check panicked; the panic was caught on its thread.
    Panicked,
    /// The check's thread could not be started.
    Spawn,
}

impl From<ReadError> for FailureKind {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::TooLong => FailureKind::TooLong,
            ReadError::Malformed => FailureKind::Malformed,
            ReadError::Signature => FailureKind::Signature,
            ReadError::Format => FailureKind::Format,
            ReadError::TooOldToRead => FailureKind::TooOldToRead,
        }
    }
}

/// The most redirects one check follows.
const MAX_REDIRECTS: usize = 5;

/// One request: GET `uri` within `remaining`, following no redirect.
pub(crate) trait Get {
    fn get(&mut self, uri: &Uri, remaining: Duration) -> Result<Reply, FailureKind>;
}

/// What one request returned; `body` holds at most `MAX_BODY + 1` bytes.
#[derive(Clone, Debug)]
pub(crate) struct Reply {
    pub(crate) status: u16,
    pub(crate) location: Option<String>,
    pub(crate) body: Vec<u8>,
}

/// One check: asks [`redirect::FIRST`], follows at most [`MAX_REDIRECTS`]
/// redirects that [`redirect::next_uri`] accepts, and reads the 200's body
/// against `keys` and `running`. `deadline` is one for the whole chain;
/// each request gets what is left of it by `now`. With no keys nothing is
/// asked.
pub(crate) fn check_once(
    keys: &[PublicKey],
    running: &str,
    get: &mut dyn Get,
    deadline: Instant,
    now: &dyn Fn() -> Instant,
) -> Result<Verdict, FailureKind> {
    if keys.is_empty() {
        return Err(FailureKind::Signature);
    }
    let mut uri = redirect::next_uri(redirect::FIRST).map_err(|()| FailureKind::Redirect)?;
    for _ in 0..=MAX_REDIRECTS {
        let remaining = deadline
            .checked_duration_since(now())
            .filter(|left| !left.is_zero())
            .ok_or(FailureKind::Timeout)?;
        let reply = get.get(&uri, remaining)?;
        match (reply.status, reply.location) {
            (200, _) => return Ok(manifest::read(&reply.body, keys, running)?),
            (301 | 302 | 303 | 307 | 308, Some(location)) => {
                uri = redirect::next_uri(&location).map_err(|()| FailureKind::Redirect)?;
            }
            _ => return Err(FailureKind::Status),
        }
    }
    Err(FailureKind::Redirect)
}
