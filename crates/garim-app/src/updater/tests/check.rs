// SPDX-License-Identifier: GPL-3.0-or-later
//! `check_once` driven by a scripted `Get`: the redirect loop, the status
//! rules and the one deadline for the whole chain.

use std::cell::Cell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::time::{Duration, Instant};

use minisign_verify::PublicKey;
use ureq::http::Uri;

use super::fixtures::{GOOD, TEST_KEY};
use crate::updater::manifest::Verdict;
use crate::updater::{FailureKind, Get, Reply, check_once};

/// Replies in order, records what was asked, and moves the shared clock
/// forward by `step` on every call.
struct Scripted {
    replies: VecDeque<Reply>,
    asked: Vec<(String, Duration)>,
    clock: Rc<Cell<Instant>>,
    step: Duration,
}

impl Get for Scripted {
    fn get(&mut self, uri: &Uri, remaining: Duration) -> Result<Reply, FailureKind> {
        self.asked.push((uri.to_string(), remaining));
        self.clock.set(self.clock.get() + self.step);
        self.replies.pop_front().ok_or(FailureKind::Connect)
    }
}

fn redirect(location: &str) -> Reply {
    Reply {
        status: 302,
        location: Some(location.to_owned()),
        body: Vec::new(),
    }
}

fn ok(body: &[u8]) -> Reply {
    Reply {
        status: 200,
        location: None,
        body: body.to_vec(),
    }
}

fn status(status: u16) -> Reply {
    Reply {
        status,
        location: None,
        body: Vec::new(),
    }
}

const ASSET: &str = "https://objects.githubusercontent.com/asset?sig=x";
const TAGGED: &str = "https://github.com/ndotcom/garim/releases/download/v0.1.1/garim-update.txt";

/// Runs one check over `replies` with a 30-second budget and a clock that
/// moves `step` per request; returns the result and what was asked.
fn run(
    keys: &[PublicKey],
    replies: Vec<Reply>,
    step: Duration,
) -> (Result<Verdict, FailureKind>, Vec<(String, Duration)>) {
    let start = Instant::now();
    let clock = Rc::new(Cell::new(start));
    let mut get = Scripted {
        replies: replies.into(),
        asked: Vec::new(),
        clock: Rc::clone(&clock),
        step,
    };
    let now = move || clock.get();
    let result = check_once(
        keys,
        "0.1.0",
        &mut get,
        start + Duration::from_secs(30),
        &now,
    );
    (result, get.asked)
}

fn keys() -> Vec<PublicKey> {
    vec![PublicKey::from_base64(TEST_KEY).unwrap()]
}

#[test]
fn a_200_after_two_redirects_is_read() {
    let (result, asked) = run(
        &keys(),
        vec![redirect(TAGGED), redirect(ASSET), ok(GOOD)],
        Duration::ZERO,
    );
    assert!(matches!(result, Ok(Verdict::Newer { .. })), "{result:?}");
    let asked: Vec<&str> = asked.iter().map(|(uri, _)| uri.as_str()).collect();
    assert_eq!(asked, [crate::updater::redirect::FIRST, TAGGED, ASSET]);
}

#[test]
fn a_404_is_a_status_failure() {
    let (result, _) = run(&keys(), vec![status(404)], Duration::ZERO);
    assert_eq!(result, Err(FailureKind::Status));
}

#[test]
fn a_redirect_without_a_location_is_a_status_failure() {
    let (result, _) = run(&keys(), vec![status(302)], Duration::ZERO);
    assert_eq!(result, Err(FailureKind::Status));
}

#[test]
fn every_redirect_status_is_followed() {
    for code in [301, 302, 303, 307, 308] {
        let mut hop = redirect(ASSET);
        hop.status = code;
        let (result, asked) = run(&keys(), vec![hop, ok(GOOD)], Duration::ZERO);
        assert!(result.is_ok(), "{code}");
        assert_eq!(asked.len(), 2, "{code}");
    }
}

#[test]
fn a_refused_location_is_a_redirect_failure_and_is_not_asked() {
    let (result, asked) = run(
        &keys(),
        vec![redirect("https://evil.example/x"), ok(GOOD)],
        Duration::ZERO,
    );
    assert_eq!(result, Err(FailureKind::Redirect));
    assert_eq!(asked.len(), 1);
}

#[test]
fn the_sixth_redirect_is_refused() {
    let five: Vec<Reply> = (0..5).map(|_| redirect(ASSET)).collect();
    let (result, asked) = run(
        &keys(),
        [five.clone(), vec![ok(GOOD)]].concat(),
        Duration::ZERO,
    );
    assert!(result.is_ok(), "five redirects are followed: {result:?}");
    assert_eq!(asked.len(), 6);

    let six: Vec<Reply> = (0..6).map(|_| redirect(ASSET)).collect();
    let (result, asked) = run(&keys(), [six, vec![ok(GOOD)]].concat(), Duration::ZERO);
    assert_eq!(result, Err(FailureKind::Redirect));
    assert_eq!(asked.len(), 6);
}

#[test]
fn the_deadline_is_one_for_the_whole_chain() {
    let (result, asked) = run(
        &keys(),
        vec![redirect(TAGGED), redirect(ASSET), redirect(ASSET), ok(GOOD)],
        Duration::from_secs(10),
    );
    assert_eq!(result, Err(FailureKind::Timeout));
    let budgets: Vec<u64> = asked.iter().map(|(_, left)| left.as_secs()).collect();
    assert_eq!(budgets, [30, 20, 10]);
}

#[test]
fn with_no_keys_nothing_is_asked() {
    let (result, asked) = run(&[], vec![ok(GOOD)], Duration::ZERO);
    assert_eq!(result, Err(FailureKind::Signature));
    assert!(asked.is_empty());
}

#[test]
fn a_reader_failure_keeps_its_kind() {
    let (result, _) = run(&keys(), vec![ok(b"a\nb\nc\nd\n")], Duration::ZERO);
    assert_eq!(result, Err(FailureKind::Signature));
    let (result, _) = run(&keys(), vec![ok(&[b'\n'; 4097])], Duration::ZERO);
    assert_eq!(result, Err(FailureKind::TooLong));
}
