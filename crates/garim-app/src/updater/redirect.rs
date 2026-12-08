// SPDX-License-Identifier: GPL-3.0-or-later
//! Which address the check asks, and which redirect it follows (ADR-0026).
//!
//! The client follows no redirect itself (`max_redirects(0)`); the check
//! follows one only when [`next_uri`] accepts its `Location`. The string is
//! parsed by the same parser the client connects with (`http::Uri`,
//! re-exported by ureq), every decision is made on the parsed parts, and
//! the request for the next hop is built from the returned value, never
//! from the string again. As a second lock the string must print back
//! unchanged, so anything the parser normalised or tolerated is refused:
//! OWASP's SSRF Prevention Cheat Sheet, "Treat parser disagreement as a
//! rejection" and "build the HTTP ... request using only validated
//! information" (`OWASP/CheatSheetSeries` at 3454b71cf515).

use ureq::http::Uri;

/// The one address a check starts from.
pub(crate) const FIRST: &str =
    "https://github.com/ndotcom/garim/releases/latest/download/garim-update.txt";

/// The parsed address when `location` is an absolute `https` URL with no
/// userinfo and no port, whose host is `github.com` or a name under
/// `githubusercontent.com` (compared in ASCII lower case, every label
/// non-empty), and which prints back exactly as written. A relative
/// `Location` is refused: GitHub sends absolute ones.
pub(crate) fn next_uri(location: &str) -> Result<Uri, ()> {
    let uri: Uri = location.parse().map_err(|_| ())?;
    let authority = uri.authority().ok_or(())?;
    // A `:` covers an empty port (`github.com:`) as well as a number.
    let plain = !authority.as_str().contains(['@', ':']);
    let host = authority.host().to_ascii_lowercase();
    let host_ok = host
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
        && host.split('.').all(|label| !label.is_empty())
        && (host == "github.com" || host.ends_with(".githubusercontent.com"));
    let https = uri.scheme_str() == Some("https");
    // The printed form, not `Uri`'s own `PartialEq<str>`, which compares
    // part by part and would let a normalised spelling through.
    let printed = uri.to_string();
    if https && plain && host_ok && printed == location {
        Ok(uri)
    } else {
        Err(())
    }
}
