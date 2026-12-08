// SPDX-License-Identifier: GPL-3.0-or-later

//! A temporary build probe for the update check's dependencies (ADR-0026):
//! it links `ring` (through `rustls`) and `minisign-verify` into a test
//! binary on every CI platform, so that a runner that cannot build them
//! fails before the updater module exists. The module's own tests replace
//! this file when the module lands.

#[test]
#[expect(
    deprecated,
    reason = "rustls 0.23.48 deprecates the function; ureq needs the provider passed, ADR-0026"
)]
fn the_updaters_crypto_crates_link() {
    let provider = rustls::crypto::ring::default_provider();
    assert!(!provider.cipher_suites.is_empty());
    // Not a key: any outcome but a panic proves the crate is linked.
    let _ = minisign_verify::PublicKey::from_base64("not a key");
}
