// SPDX-License-Identifier: GPL-3.0-or-later
//! What a capture process checks of its own hardening (D13; ADR-0018),
//! in one home: the same values `garim-app`'s `harden` sets in the host,
//! pinned equal by `garim-app`'s test
//! `the_childs_hardening_values_equal_hardens` until `harden` reads them
//! from here (the lanes' slices). Plain numbers, the same on every system,
//! so the pinning test is written once per system without this crate
//! naming any system's types.

/// Windows: the error-mode bits the process must carry,
/// `SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX` (no error boxes).
pub const WINDOWS_ERROR_MODE: u32 = 0x0001 | 0x0002;

/// Windows: the fault-reporting flags the process sets,
/// `WER_FAULT_REPORTING_FLAG_NOHEAP` (no heap in an error report).
pub const WINDOWS_FAULT_REPORTING_FLAGS: u32 = 0x0001;

/// macOS and Linux: the core-dump limit, soft and hard.
pub const CORE_LIMIT: u64 = 0;
