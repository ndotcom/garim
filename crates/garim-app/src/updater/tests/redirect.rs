// SPDX-License-Identifier: GPL-3.0-or-later
//! The redirect rule's tests: which `Location` values the check follows.

use crate::updater::redirect::{FIRST, next_uri};

/// A real chain, captured with `curl -sIL` on 2026-12-08 at 06:19:56 UTC
/// from `https://github.com/jedisct1/minisign/releases/latest/download/minisign-2.0.0-macos.zip.minisig`
/// (a public release of another public project; Garim has no release
/// yet). The second address is GitHub's signed, time-limited asset URL; it
/// names that project's public asset and holds no user data
/// (`tests/fixtures/SOURCES.md`).
const REAL_CHAIN: [&str; 2] = [
    "https://github.com/jedisct1/minisign/releases/download/2.0.0/minisign-2.0.0-macos.zip.minisig",
    "https://release-assets.githubusercontent.com/github-production-release-asset/37023739/d657fb10-6036-483c-8d1d-3b38fbf18db7?sp=r&sv=2018-11-09&sr=b&spr=https&se=2026-12-08T07%3A16%3A08Z&rscd=attachment%3B+filename%3Dminisign-2.0.0-macos.zip.minisig&rsct=application%2Foctet-stream&skoid=96c2d410-5711-43a1-aedd-ab1947aa7ab0&sktid=398a6654-997b-47e9-b12b-9515b896b4de&skt=2026-12-08T06%3A16%3A05Z&ske=2026-12-08T07%3A16%3A08Z&sks=b&skv=2018-11-09&sig=LbUZARg1F0W0yW9%2FPE0wJYrz5%2BbiDg3Tu0%2FC6iQkk28%3D&jwt=eyJ0eXAiOiJKV1QiLCJhbGciOiJIUzI1NiJ9.eyJpc3MiOiJnaXRodWIuY29tIiwiYXVkIjoicmVsZWFzZS1hc3NldHMuZ2l0aHVidXNlcmNvbnRlbnQuY29tIiwia2V5Ijoia2V5MSIsImV4cCI6MTc5NjcxMTA4OSwibmJmIjoxNzk2NzEwNzg5LCJwYXRoIjoicmVsZWFzZWFzc2V0cHJvZHVjdGlvbi5ibG9iLmNvcmUud2luZG93cy5uZXQifQ.yqhwa4ZtUP1IcTWA-tCG9F8ugHm_t3rmsyjdWIsrRVQ&response-content-disposition=attachment%3B%20filename%3Dminisign-2.0.0-macos.zip.minisig&response-content-type=application%2Foctet-stream",
];

fn follows(location: &str) -> bool {
    next_uri(location).is_ok()
}

#[test]
fn github_and_its_asset_hosts_are_followed() {
    for location in [
        "https://github.com/ndotcom/garim/releases/download/v0.1.1/garim-update.txt",
        "https://objects.githubusercontent.com/x?y=z",
        "https://release-assets.githubusercontent.com/a/b",
    ] {
        assert!(follows(location), "{location}");
    }
}

#[test]
fn a_real_github_asset_redirect_passes() {
    for location in REAL_CHAIN {
        let uri = next_uri(location).unwrap();
        assert_eq!(uri.to_string(), location);
    }
}

#[test]
fn the_constant_address_passes_its_own_rule() {
    assert_eq!(next_uri(FIRST).unwrap().to_string(), FIRST);
}

#[test]
fn http_is_refused() {
    assert!(!follows("http://github.com/x"));
    assert!(!follows("ftp://github.com/x"));
}

#[test]
fn a_host_that_only_ends_like_the_asset_host_is_refused() {
    assert!(!follows("https://evilgithubusercontent.com/x"));
    assert!(!follows("https://githubusercontent.com/x"));
    assert!(!follows("https://evilgithub.com/x"));
}

#[test]
fn a_host_that_only_starts_like_github_is_refused() {
    assert!(!follows("https://githubusercontent.com.evil.example/x"));
    assert!(!follows("https://github.com.evil.example/x"));
    assert!(!follows("https://a.githubusercontent.com.evil.example/x"));
}

#[test]
fn userinfo_is_refused() {
    assert!(!follows("https://github.com@evil.example/x"));
    assert!(!follows("https://user@github.com/x"));
    assert!(!follows(
        "https://user:pass@objects.githubusercontent.com/x"
    ));
}

#[test]
fn a_port_a_relative_location_and_a_trailing_dot_are_refused() {
    for location in [
        "https://github.com:443/x",
        "https://github.com:8443/x",
        "https://github.com:/x",
        "/ndotcom/garim/releases/download/v0.1.1/garim-update.txt",
        "//github.com/x",
        "github.com/x",
        "https://github.com./x",
        "https://objects.githubusercontent.com./x",
    ] {
        assert!(!follows(location), "{location}");
    }
}

#[test]
fn a_query_or_fragment_before_the_host_suffix_is_refused() {
    assert!(!follows("https://evil.example?.githubusercontent.com/"));
    assert!(!follows("https://evil.example#.githubusercontent.com/"));
    assert!(!follows("https://evil.example/.githubusercontent.com/"));
}

#[test]
fn a_backslash_a_percent_a_space_and_a_control_byte_in_the_host_are_refused() {
    for location in [
        "https://evil.example\\.githubusercontent.com/",
        "https://evil.example%2f.githubusercontent.com/",
        "https://git%68ub.com/x",
        "https://evil.example .githubusercontent.com/",
        "https://evil.example\t.githubusercontent.com/",
        "https://evil.example\u{0}.githubusercontent.com/",
        "https://github.com/x\n",
        " https://github.com/x",
        "https://gíthub.com/x",
    ] {
        assert!(!follows(location), "{location:?}");
    }
}

#[test]
fn an_empty_label_is_refused() {
    assert!(!follows("https://.githubusercontent.com/"));
    assert!(!follows("https://a..githubusercontent.com/"));
}

#[test]
fn an_upper_case_scheme_or_host_is_refused_or_lowered_as_the_parser_does() {
    // `http::Uri` prints an upper-case `HTTPS` back as `https`, so the
    // round-trip lock refuses it; an upper-case host is kept as written and
    // printed back unchanged, and the host rule compares it in lower case.
    assert_eq!(
        "HTTPS://github.com/x"
            .parse::<ureq::http::Uri>()
            .unwrap()
            .to_string(),
        "https://github.com/x"
    );
    assert!(!follows("HTTPS://github.com/x"));
    assert!(follows("https://GITHUB.COM/x"));
    assert!(follows("https://Objects.GitHubUserContent.com/x"));
}
