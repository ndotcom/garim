// SPDX-License-Identifier: GPL-3.0-or-later
//! The one HTTPS GET of the update check (ADR-0026), and the only file of
//! the app that names the HTTP client or TLS.
//!
//! What the request carries is set here and nowhere else: `User-Agent:
//! Garim`, `Accept: application/octet-stream`, no `Accept-Encoding`, no
//! proxy (the default reads `ALL_PROXY`/`HTTPS_PROXY`/`HTTP_PROXY`), no
//! redirect followed by the client (the check follows them itself, by its
//! own rule), `https` only, a non-200 status returned rather than turned
//! into an error, the `ring` provider passed explicitly (ureq panics with
//! none) and the system's certificate verifier. ureq's errors become a
//! `FailureKind` and are never logged as text.

use std::io::{self, ErrorKind, Read};
use std::sync::Arc;
use std::time::Duration;

use ureq::Agent;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::http::header::LOCATION;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::unversioned::resolver::Resolver;
use ureq::unversioned::transport::Connector;

use super::manifest::MAX_BODY;
use super::{FailureKind, Get, GetBody, Opened, Reply};

/// The product's request, over ureq's default connector and resolver.
pub(crate) struct Fetch {
    agent: Agent,
}

impl Fetch {
    /// Not in the crate's test build: a unit test's handle has no real
    /// client, and tests reach the wire code through [`Fetch::through`].
    #[cfg(not(test))]
    pub(crate) fn new() -> Fetch {
        use ureq::unversioned::resolver::DefaultResolver;
        use ureq::unversioned::transport::DefaultConnector;
        Fetch::through(DefaultConnector::new(), DefaultResolver::default())
    }

    /// The same configuration over another connector and resolver: the
    /// tests' recorder.
    pub(super) fn through(connector: impl Connector, resolver: impl Resolver) -> Fetch {
        #[expect(
            clippy::disallowed_methods,
            reason = "the one networked module builds its agent here, ADR-0026"
        )]
        let agent = Agent::with_parts(config(), connector, resolver);
        Fetch { agent }
    }
}

/// The product's configuration.
pub(super) fn config() -> Config {
    Config::builder()
        .user_agent("Garim")
        .accept("application/octet-stream")
        .accept_encoding("")
        .proxy(None)
        .max_redirects(0)
        .http_status_as_error(false)
        .https_only(true)
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .root_certs(RootCerts::PlatformVerifier)
                .unversioned_rustls_crypto_provider(Arc::new(ring_provider()))
                .build(),
        )
        .build()
}

#[expect(
    deprecated,
    reason = "rustls 0.23.48 deprecates the function; ureq needs the provider passed, ADR-0026"
)]
fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

impl Get for Fetch {
    fn get(&mut self, uri: &Uri, remaining: Duration) -> Result<Reply, FailureKind> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the one networked call, ADR-0026"
        )]
        let request = self.agent.get(uri.clone());
        let response = request
            .config()
            .timeout_global(Some(remaining))
            .build()
            .call()
            .map_err(|error| kind(&error))?;
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let mut body = Vec::new();
        response
            .into_body()
            .into_reader()
            .take(MAX_BODY as u64 + 1)
            .read_to_end(&mut body)
            .map_err(|error| body_error_kind(&error))?;
        Ok(Reply {
            status,
            location,
            body,
        })
    }
}

/// The longest one read of a download may wait (ureq 3.6.0,
/// `timeout_per_read`: "Max duration for each transport read. This covers
/// headers, body, TLS handshakes … The timeout restarts for each read …
/// DNS and TCP connection establishment are not covered"). A stalled body
/// ends with [`FailureKind::Timeout`] after it, long before the total
/// deadline; it also bounds how long a stopped download's thread can stay
/// in one read. 60 s is the one stall figure the precedents give
/// (electron-updater's socket idle default).
pub(super) const STALL_BOUND: Duration = Duration::from_secs(60);

impl GetBody for Fetch {
    /// The same request as [`Get::get`]; the client's global timeout also
    /// bounds every read of the body (ureq 3.6.0, `timeout_global`: "The
    /// budget continues after the response is returned, while its body is
    /// read"), each read is bounded by [`STALL_BOUND`], and
    /// without the client's `gzip` feature a compressed body is handed over
    /// as sent, so what the caller hashes is what the server sent.
    fn open(&mut self, uri: &Uri, remaining: Duration) -> Result<Opened, FailureKind> {
        #[expect(
            clippy::disallowed_methods,
            reason = "the networked call of the download, ADR-0029"
        )]
        let request = self.agent.get(uri.clone());
        let response = request
            .config()
            .timeout_global(Some(remaining))
            .timeout_per_read(Some(STALL_BOUND))
            .build()
            .call()
            .map_err(|error| kind(&error))?;
        let status = response.status().as_u16();
        let location = response
            .headers()
            .get(LOCATION)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let length = response.body().content_length();
        Ok(Opened {
            status,
            location,
            length,
            body: Box::new(response.into_body().into_reader()),
        })
    }
}

/// The kind of an error met while reading the body. ureq hands its own
/// errors over there as `io::Error::other(ureq::Error)` (kind `Other`), so
/// the one inside decides when there is one.
pub(super) fn body_error_kind(error: &io::Error) -> FailureKind {
    match error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<ureq::Error>())
    {
        Some(inner) => kind(inner),
        None if error.kind() == ErrorKind::TimedOut => FailureKind::Timeout,
        None => FailureKind::Connect,
    }
}

fn kind(error: &ureq::Error) -> FailureKind {
    match error {
        ureq::Error::Timeout(_) => FailureKind::Timeout,
        ureq::Error::Io(error) if error.kind() == ErrorKind::TimedOut => FailureKind::Timeout,
        ureq::Error::Tls(_) | ureq::Error::Rustls(_) | ureq::Error::TlsRequired => FailureKind::Tls,
        _ => FailureKind::Connect,
    }
}
