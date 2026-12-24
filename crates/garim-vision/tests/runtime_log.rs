// SPDX-License-Identifier: GPL-3.0-or-later
//! The runtime says once that it is initialised.
//!
//! A binary of its own: the line comes from the process's first call, so
//! this test must make it.

#![expect(clippy::unwrap_used, reason = "a failed load fails the test")]

#[expect(dead_code, reason = "this binary uses only the library path")]
mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};

use garim_vision::runtime::{RuntimeError, onnx_runtime};

/// One event `garim_vision` sent: its level, its message, and each other
/// field's name and `Debug` value.
type Recorded = (tracing::Level, String, Vec<(String, String)>);

/// Records the events whose target begins with `garim_vision`; `ort`'s own
/// events (its `tracing` feature is on) are left out. `enabled` takes
/// everything, so the product's callsites behave as without it.
struct Recorder(Arc<Mutex<Vec<Recorded>>>);

struct Fields<'a>(&'a mut String, &'a mut Vec<(String, String)>);

impl tracing::field::Visit for Fields<'_> {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            *self.0 = format!("{value:?}");
        } else {
            self.1.push((field.name().to_owned(), format!("{value:?}")));
        }
    }
}

impl tracing::Subscriber for Recorder {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        if !event.metadata().target().starts_with("garim_vision") {
            return;
        }
        let (mut message, mut fields) = (String::new(), Vec::new());
        event.record(&mut Fields(&mut message, &mut fields));
        let level = *event.metadata().level();
        self.0.lock().unwrap().push((level, message, fields));
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}

#[test]
fn the_runtime_says_it_is_initialised() {
    let events = Arc::default();
    let recorder = Recorder(Arc::clone(&events));
    let library = common::library_path();
    let line = (
        tracing::Level::INFO,
        "ONNX Runtime initialised".to_owned(),
        Vec::new(),
    );
    tracing::subscriber::with_default(recorder, || {
        // Refused before anything is loaded or stored: no line.
        let refused = onnx_runtime(Path::new("relative"));
        assert!(
            matches!(refused, Err(RuntimeError::RelativePath(_))),
            "{refused:?}"
        );
        assert_eq!(*events.lock().unwrap(), []);
        onnx_runtime(&library).unwrap();
        assert_eq!(*events.lock().unwrap(), std::slice::from_ref(&line));
        onnx_runtime(&library).unwrap();
    });
    assert_eq!(*events.lock().unwrap(), [line]);
}
