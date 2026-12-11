// SPDX-License-Identifier: GPL-3.0-or-later
//! The source `main` makes answers a reader count on Windows: the
//! system's answer to "may a reader's use start a loop" reaches the real
//! source through the gate. One test in a binary of its own:
//! `RealSource::new` is called once per process. It makes the reader
//! watch under the product's own names in the session: beside a running
//! Garim it reads an unknown count, and on a machine where a program
//! holds Garim Camera's filter it may count that reader and beat for it
//! while the test runs. A Garim started while this test runs finds the
//! watch's names taken and may read an unknown count until the test's
//! process ends. Not to be run on a machine where a program is reading
//! Garim Camera: the watch made here beats for that reader as a host
//! would.
#![cfg(windows)]

#[test]
fn the_real_source_answers_a_reader_count_on_windows() {
    let source = garim_app::source::RealSource::new(None, garim_app::artwork::load())
        .with_reader_demand(garim_app::platform::reader_demand(
            garim_app::platform::SYSTEM,
        ));
    let count = garim_app::keeper::LoopSource::readers(&source);
    // `None` is a source without reader demand, or without a watch.
    assert!(count.is_some(), "{count:?}");
}
