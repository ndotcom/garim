// SPDX-License-Identifier: GPL-3.0-or-later
//! The capture child's read-back of its own hardening (ADR-0018's
//! amendment of 2026-12-30, item 2). The pure tests decide on made-up
//! states. The others read this test process itself after the test handler
//! was installed in it; each needs a process of its own, which nextest
//! gives every test, and skips itself with a line that says so under a
//! plain `cargo test`, where the tests share one process and the test
//! handler would end every other test's fault with its status.

use crate::macos::hardened::{
    self, Action, State, carries_hardening, harden_for_a_test, install_the_test_handler,
    process_is_hardened,
};
use crate::process::hardening::MACOS_FATAL_SIGNALS;

/// A made-up handler address, neither the default action nor "ignored".
const HANDLER: usize = 0x1000_2000;

/// What the hardening leaves when it installed [`HANDLER`].
fn hardened_state() -> State {
    State {
        core_limit: (0, 0),
        actions: [Action {
            handler: HANDLER,
            flags: libc::SA_ONSTACK,
        }; 9],
        any_blocked: false,
        stack_disabled: false,
    }
}

#[test]
fn the_steps_state_carries() {
    assert!(carries_hardening(&hardened_state(), HANDLER));
}

#[test]
fn a_soft_core_limit_above_zero_does_not_carry() {
    let mut state = hardened_state();
    state.core_limit = (1, 0);
    assert!(!carries_hardening(&state, HANDLER));
}

#[test]
fn a_hard_core_limit_above_zero_does_not_carry() {
    let mut state = hardened_state();
    state.core_limit = (0, u64::MAX);
    assert!(!carries_hardening(&state, HANDLER));
}

/// One signal at a time, at each of the nine places.
fn with_one_action(at: usize, action: Action) -> State {
    let mut state = hardened_state();
    state.actions[at] = action;
    state
}

#[test]
fn a_signal_at_its_default_does_not_carry() {
    for at in 0..9 {
        let state = with_one_action(
            at,
            Action {
                handler: libc::SIG_DFL,
                flags: libc::SA_ONSTACK,
            },
        );
        assert!(!carries_hardening(&state, HANDLER), "signal at {at}");
    }
}

#[test]
fn an_ignored_signal_does_not_carry() {
    for at in 0..9 {
        let state = with_one_action(
            at,
            Action {
                handler: libc::SIG_IGN,
                flags: libc::SA_ONSTACK,
            },
        );
        assert!(!carries_hardening(&state, HANDLER), "signal at {at}");
    }
}

#[test]
fn another_handler_on_one_signal_does_not_carry() {
    for at in 0..9 {
        let state = with_one_action(
            at,
            Action {
                handler: HANDLER + 16,
                flags: libc::SA_ONSTACK,
            },
        );
        assert!(!carries_hardening(&state, HANDLER), "signal at {at}");
    }
}

/// A state whose every action is the default action (or "ignored") does
/// not carry when that is also the address stated.
#[test]
fn the_default_action_stated_as_the_handler_does_not_carry() {
    for stated in [libc::SIG_DFL, libc::SIG_IGN] {
        let mut state = hardened_state();
        state.actions = [Action {
            handler: stated,
            flags: libc::SA_ONSTACK,
        }; 9];
        assert!(!carries_hardening(&state, stated), "{stated}");
    }
}

#[test]
fn a_siginfo_handler_does_not_carry() {
    for at in 0..9 {
        let state = with_one_action(
            at,
            Action {
                handler: HANDLER,
                flags: libc::SA_ONSTACK | libc::SA_SIGINFO,
            },
        );
        assert!(!carries_hardening(&state, HANDLER), "signal at {at}");
    }
}

#[test]
fn a_handler_off_the_alternate_stack_does_not_carry() {
    for at in 0..9 {
        let state = with_one_action(
            at,
            Action {
                handler: HANDLER,
                flags: 0,
            },
        );
        assert!(!carries_hardening(&state, HANDLER), "signal at {at}");
    }
}

#[test]
fn a_blocked_signal_does_not_carry() {
    let mut state = hardened_state();
    state.any_blocked = true;
    assert!(!carries_hardening(&state, HANDLER));
}

#[test]
fn no_alternate_stack_does_not_carry() {
    let mut state = hardened_state();
    state.stack_disabled = true;
    assert!(!carries_hardening(&state, HANDLER));
}

/// The kernel may report bits the installer did not set.
#[test]
fn extra_flag_bits_still_carry() {
    let mut state = hardened_state();
    state.actions = [Action {
        handler: HANDLER,
        flags: libc::SA_ONSTACK | libc::SA_RESTART | libc::SA_NODEFER,
    }; 9];
    assert!(carries_hardening(&state, HANDLER));
}

/// Whether this test runs in a process of its own, as nextest gives every
/// test; says so when it skips.
fn in_its_own_process(test: &str) -> bool {
    let own = std::env::var_os("NEXTEST_RUN_ID").is_some();
    if !own {
        println!(
            "{test} is skipped: outside nextest the tests share a process, which it would \
             leave with the test handler installed"
        );
    }
    own
}

#[test]
fn a_hardened_test_process_reads_as_hardened() {
    if !in_its_own_process("a_hardened_test_process_reads_as_hardened") {
        return;
    }
    let address = harden_for_a_test().unwrap();
    assert!(process_is_hardened(address));
    assert!(!process_is_hardened(address + 16));
}

/// Each of the nine in turn, so that a read that reads fewer signals than
/// nine is caught wherever it stops.
#[test]
fn one_signal_reset_after_hardening_does_not_read_as_hardened() {
    if !in_its_own_process("one_signal_reset_after_hardening_does_not_read_as_hardened") {
        return;
    }
    for signal in MACOS_FATAL_SIGNALS {
        let address = harden_for_a_test().unwrap();
        assert!(process_is_hardened(address), "signal {signal}");
        assert!(hardened::reset_to_default(signal), "signal {signal}");
        assert!(!process_is_hardened(address), "signal {signal}");
    }
}

/// Each of the nine in turn, blocked on the calling thread.
#[test]
fn a_blocked_signal_after_hardening_does_not_read_as_hardened() {
    if !in_its_own_process("a_blocked_signal_after_hardening_does_not_read_as_hardened") {
        return;
    }
    let address = harden_for_a_test().unwrap();
    for signal in MACOS_FATAL_SIGNALS {
        assert!(process_is_hardened(address), "signal {signal}");
        assert!(hardened::block_on_this_thread(signal, true), "{signal}");
        assert!(!process_is_hardened(address), "signal {signal}");
        assert!(hardened::block_on_this_thread(signal, false), "{signal}");
    }
    assert!(process_is_hardened(address));
}

#[test]
fn a_disabled_alternate_stack_does_not_read_as_hardened() {
    if !in_its_own_process("a_disabled_alternate_stack_does_not_read_as_hardened") {
        return;
    }
    let address = harden_for_a_test().unwrap();
    assert!(process_is_hardened(address));
    hardened::disable_this_threads_alternate_stack().unwrap();
    assert!(!process_is_hardened(address));
}

/// The handler installed alone leaves the core limit the environment's,
/// which this test can tell apart only while the hard limit is above 0.
#[test]
fn the_handler_without_the_core_limit_does_not_read_as_hardened() {
    if !in_its_own_process("the_handler_without_the_core_limit_does_not_read_as_hardened") {
        return;
    }
    if hardened::hard_core_limit() == Some(0) {
        println!(
            "the_handler_without_the_core_limit_does_not_read_as_hardened is skipped: the \
             environment's hard core limit is already 0"
        );
        return;
    }
    let address = install_the_test_handler().unwrap();
    assert!(!process_is_hardened(address));
}
