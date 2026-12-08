// SPDX-License-Identifier: GPL-3.0-or-later
//! A connector that records what ureq transmits and replays a canned
//! reply, given to the product's own `Fetch` in place of ureq's default
//! chain, so the wire tests see the plaintext request ureq writes without a
//! socket. It does not prove TLS, the platform verifier or the proxy
//! setting (a custom connector replaces ureq's proxy connector too).
//! `is_tls` answers true because ureq refuses `https` on a transport that is
//! not TLS (ureq 3.6.0 `run.rs:414`); ureq's own test transport does the same.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, Transport,
};

/// Hands out one [`Recording`] per connection; `sent` collects the bytes of
/// every connection, `connections` counts them.
#[derive(Debug, Clone)]
pub(crate) struct Recorder {
    pub(crate) sent: Arc<Mutex<Vec<u8>>>,
    pub(crate) connections: Arc<Mutex<usize>>,
    reply: Arc<Vec<u8>>,
}

impl Recorder {
    pub(crate) fn replying(reply: &[u8]) -> Recorder {
        Recorder {
            sent: Arc::default(),
            connections: Arc::default(),
            reply: Arc::new(reply.to_vec()),
        }
    }
}

impl Connector for Recorder {
    type Out = Recording;

    fn connect(
        &self,
        _details: &ConnectionDetails,
        _chained: Option<()>,
    ) -> Result<Option<Recording>, ureq::Error> {
        *self.connections.lock().unwrap() += 1;
        Ok(Some(Recording {
            buffers: LazyBuffers::new(16 * 1024, 16 * 1024),
            sent: Arc::clone(&self.sent),
            reply: Some(self.reply.to_vec()),
        }))
    }
}

#[derive(Debug)]
pub(crate) struct Recording {
    buffers: LazyBuffers,
    sent: Arc<Mutex<Vec<u8>>>,
    reply: Option<Vec<u8>>,
}

impl Transport for Recording {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, _timeout: NextTimeout) -> Result<(), ureq::Error> {
        let output = &self.buffers.output()[..amount];
        self.sent.lock().unwrap().extend_from_slice(output);
        Ok(())
    }

    fn await_input(&mut self, _timeout: NextTimeout) -> Result<bool, ureq::Error> {
        let Some(reply) = self.reply.take() else {
            return Ok(false);
        };
        let input = self.buffers.input_append_buf();
        input[..reply.len()].copy_from_slice(&reply);
        self.buffers.input_appended(reply.len());
        Ok(true)
    }

    fn is_open(&mut self) -> bool {
        true
    }

    fn is_tls(&self) -> bool {
        true
    }
}

/// Resolves every name to one documentation address (RFC 5737), never used.
#[derive(Debug)]
pub(crate) struct OneAddress;

impl Resolver for OneAddress {
    fn resolve(
        &self,
        _uri: &Uri,
        _config: &Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut addresses = self.empty();
        addresses.push(SocketAddr::from(([192, 0, 2, 1], 443)));
        Ok(addresses)
    }
}
