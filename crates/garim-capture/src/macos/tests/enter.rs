// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture start's token: only an endpoint name of exactly the form
//! the host makes is taken, before the entry touches a descriptor. And a
//! panic in the entry's first steps ends with the panic's code.

use crate::macos::enter::{caught, endpoint_name};
use crate::macos::rendezvous::{NAME_PREFIX, endpoint_name_of, is_endpoint_name};
use crate::process::child::EXIT_PANICKED;

/// A panic in a step before the camera thread is the panic's code (3),
/// not the runtime's own exit; a step's value and its refusal's code pass
/// through unchanged.
#[test]
fn a_panic_in_the_first_steps_is_the_panic_code() {
    let panicked = caught(|| -> Result<(), u8> { panic!("a panic before the camera thread") });
    assert_eq!(panicked, Err(EXIT_PANICKED));
    assert_eq!(caught(|| Ok::<_, u8>(7)), Ok(7));
    assert_eq!(caught(|| Err::<(), _>(2)), Err(2));
}

/// A name of the host's form, through the host's own maker.
fn a_real_name() -> String {
    let random: [u8; 16] = std::array::from_fn(|i| (i as u8).wrapping_mul(37) ^ 0xA5);
    endpoint_name_of(&random)
}

/// `NAME_PREFIX`, a dot and `digits`.
fn with_digits(digits: &str) -> String {
    format!("{NAME_PREFIX}.{digits}")
}

fn refused(token: &str) {
    assert!(endpoint_name(token).is_none(), "{token:?}");
    assert!(!is_endpoint_name(token), "{token:?}");
}

#[test]
fn a_real_endpoint_name_is_taken() {
    let name = a_real_name();
    assert!(is_endpoint_name(&name), "{name}");
    let taken = endpoint_name(&name).unwrap();
    assert_eq!(taken.to_str().unwrap(), name);
    let zeros = with_digits(&"0".repeat(32));
    assert_eq!(endpoint_name(&zeros).unwrap().to_str().unwrap(), zeros);
}

#[test]
fn the_empty_token_is_refused() {
    refused("");
}

#[test]
fn garbage_is_refused() {
    for token in [
        "garbage",
        ".",
        "--capture-process=",
        " ",
        "0".repeat(32).as_str(),
    ] {
        refused(token);
    }
}

#[test]
fn another_prefix_is_refused() {
    let digits = "0123456789abcdef".repeat(2);
    let mut other = String::from(NAME_PREFIX);
    other.pop();
    for token in [
        format!("{other}x.{digits}"),
        format!("{NAME_PREFIX}{digits}"),
        format!("{NAME_PREFIX}-{digits}"),
        format!("{NAME_PREFIX}..{digits}"),
        format!(" {NAME_PREFIX}.{digits}"),
        format!("x{NAME_PREFIX}.{digits}"),
        format!("{}.{digits}", NAME_PREFIX.to_uppercase()),
    ] {
        refused(&token);
    }
}

#[test]
fn thirty_one_and_thirty_three_digits_are_refused() {
    refused(&with_digits(&"a".repeat(31)));
    refused(&with_digits(&"a".repeat(33)));
    refused(&with_digits(""));
    assert!(is_endpoint_name(&with_digits(&"a".repeat(32))));
}

#[test]
fn an_upper_case_digit_is_refused() {
    let digits = "0123456789abcdef".repeat(2);
    for at in 0..32 {
        let mut upper = digits.clone().into_bytes();
        upper[at] = upper[at].to_ascii_uppercase();
        let upper = String::from_utf8(upper).unwrap();
        if upper != digits {
            refused(&with_digits(&upper));
        }
    }
    refused(&with_digits(&"A".repeat(32)));
}

#[test]
fn a_non_hex_digit_is_refused() {
    for odd in ["g", "z", " ", "-", ".", "/"] {
        let digits = format!("{}{odd}", "0".repeat(31));
        refused(&with_digits(&digits));
        let first = format!("{odd}{}", "0".repeat(31));
        refused(&with_digits(&first));
    }
}

#[test]
fn an_inner_nul_is_refused() {
    refused(&with_digits(&format!(
        "{}\0{}",
        "0".repeat(16),
        "0".repeat(15)
    )));
    refused(&format!("{}\0", with_digits(&"0".repeat(32))));
    refused(&format!("{NAME_PREFIX}\0{}", "0".repeat(32)));
}
