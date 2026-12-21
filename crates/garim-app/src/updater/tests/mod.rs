// SPDX-License-Identifier: GPL-3.0-or-later
//! The updater's tests. Nothing here opens a socket or sleeps; time is a
//! clock the test moves itself.

mod check;
mod conditions;
mod download;
mod fixtures;
mod handle;
mod install;
mod payload;
mod reader;
mod recorder;
mod redirect;
mod schedule;
mod self_check;
mod setup;
mod wire;
