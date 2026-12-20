// SPDX-License-Identifier: GPL-3.0-or-later
//! What the product's `Fetch` writes on the wire, through the recorder, and
//! the configuration it builds.

use std::collections::BTreeSet;
use std::io::Read as _;
use std::time::Duration;

use super::recorder::{OneAddress, Recorder};
use crate::updater::fetch::{Fetch, body_error_kind, config};
use crate::updater::redirect::{FIRST, next_uri};
use crate::updater::{FailureKind, Get, GetBody, Opened, Reply};

fn fetch_first(recorder: &Recorder) -> Reply {
    let mut fetch = Fetch::through(recorder.clone(), OneAddress);
    fetch
        .get(&next_uri(FIRST).unwrap(), Duration::from_secs(30))
        .unwrap()
}

/// The request line and the headers as a set of lower-case `name: value`.
fn request(recorder: &Recorder) -> (String, BTreeSet<String>) {
    let sent = String::from_utf8(recorder.sent.lock().unwrap().clone()).unwrap();
    let head = sent.strip_suffix("\r\n\r\n").expect("one request, no body");
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap().to_owned();
    let headers = lines
        .map(|line| {
            let (name, value) = line.split_once(':').unwrap();
            format!("{}: {}", name.to_ascii_lowercase(), value.trim())
        })
        .collect();
    (first, headers)
}

#[test]
fn the_request_carries_exactly_the_listed_headers() {
    let recorder = Recorder::replying(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhi");
    let reply = fetch_first(&recorder);
    assert_eq!((reply.status, reply.body.as_slice()), (200, &b"hi"[..]));
    let (first, headers) = request(&recorder);
    assert_eq!(
        first,
        "GET /ndotcom/garim/releases/latest/download/garim-update.txt HTTP/1.1"
    );
    let expected: BTreeSet<String> = [
        "host: github.com",
        "user-agent: Garim",
        "accept: application/octet-stream",
    ]
    .map(str::to_owned)
    .into();
    assert_eq!(headers, expected);
}

#[test]
fn a_redirect_is_returned_not_followed_by_the_client() {
    let recorder = Recorder::replying(
        b"HTTP/1.1 302 Found\r\nlocation: https://objects.githubusercontent.com/x\r\ncontent-length: 0\r\n\r\n",
    );
    let reply = fetch_first(&recorder);
    assert_eq!(reply.status, 302);
    assert_eq!(
        reply.location.as_deref(),
        Some("https://objects.githubusercontent.com/x")
    );
    assert_eq!(*recorder.connections.lock().unwrap(), 1);
}

#[test]
fn an_error_status_is_returned_as_a_status() {
    let recorder = Recorder::replying(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n");
    assert_eq!(fetch_first(&recorder).status, 404);
}

#[test]
fn at_most_one_byte_past_the_bound_is_read() {
    let mut reply = b"HTTP/1.1 200 OK\r\ncontent-length: 6000\r\n\r\n".to_vec();
    reply.resize(reply.len() + 6000, b'x');
    let recorder = Recorder::replying(&reply);
    assert_eq!(fetch_first(&recorder).body.len(), 4097);
}

fn open_first(recorder: &Recorder) -> Opened {
    let mut fetch = Fetch::through(recorder.clone(), OneAddress);
    fetch
        .open(&next_uri(FIRST).unwrap(), Duration::from_secs(30))
        .unwrap()
}

#[test]
fn open_sends_the_same_request_as_get() {
    let reply = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nhi";
    let by_get = Recorder::replying(reply);
    let by_open = Recorder::replying(reply);
    fetch_first(&by_get);
    open_first(&by_open);
    let sent = |recorder: &Recorder| recorder.sent.lock().unwrap().clone();
    assert!(!sent(&by_get).is_empty());
    assert_eq!(sent(&by_open), sent(&by_get));
}

#[test]
fn open_gives_the_declared_length_and_the_body() {
    let recorder = Recorder::replying(b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\n\r\nhello");
    let mut opened = open_first(&recorder);
    assert_eq!((opened.status, opened.length), (200, Some(5)));
    let mut body = Vec::new();
    opened.body.read_to_end(&mut body).unwrap();
    assert_eq!(body, b"hello");
}

#[test]
fn open_follows_no_redirect() {
    let recorder = Recorder::replying(
        b"HTTP/1.1 302 Found\r\nlocation: https://objects.githubusercontent.com/x\r\ncontent-length: 0\r\n\r\n",
    );
    let opened = open_first(&recorder);
    assert_eq!(opened.status, 302);
    assert_eq!(
        opened.location.as_deref(),
        Some("https://objects.githubusercontent.com/x")
    );
    assert_eq!(*recorder.connections.lock().unwrap(), 1);
}

#[test]
fn the_products_configuration_has_no_proxy() {
    assert!(config().proxy().is_none());
}

#[test]
fn the_products_configuration_follows_no_redirect_and_allows_https_only() {
    let config = config();
    assert_eq!(config.max_redirects(), 0);
    assert!(config.https_only());
    assert!(!config.http_status_as_error());
}

#[test]
fn a_timeout_while_reading_the_body_is_a_timeout() {
    // ureq hands a body read's own error over as `io::Error::other`, kind
    // `Other`, with the `ureq::Error` inside.
    let wrapped = std::io::Error::other(ureq::Error::Timeout(ureq::Timeout::Global));
    assert_eq!(body_error_kind(&wrapped), FailureKind::Timeout);
    let tls = std::io::Error::other(ureq::Error::TlsRequired);
    assert_eq!(body_error_kind(&tls), FailureKind::Tls);
    let timed_out = std::io::Error::from(std::io::ErrorKind::TimedOut);
    assert_eq!(body_error_kind(&timed_out), FailureKind::Timeout);
    let reset = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
    assert_eq!(body_error_kind(&reset), FailureKind::Connect);
}
