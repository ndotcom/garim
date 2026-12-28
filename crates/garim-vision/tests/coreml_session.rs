// SPDX-License-Identifier: GPL-3.0-or-later
//! The multiclass segmenter on ONNX Runtime's CoreML provider
//! (`Provider::CoreMl`, ADR-0028's amendment of 2026-12-14), against the
//! library CI fetches (`GARIM_ONNXRUNTIME_TEST_LIBRARY`).
//!
//! Where the provider cannot be registered (a library without CoreML: the
//! Linux and Windows runners) the session build fails, and each test prints
//! why it is skipped and passes; nothing here claims that CoreML exists.
//! Each test hands the runtime a cache directory of its own under the
//! system's temporary directory and removes it, and removes nothing else.
//! Building a CoreML session also makes Apple's runtime write entries of
//! its own under the user's cache folder, named for this test binary
//! (`~/Library/Caches/<binary>/com.apple.e5rt.e5bundlecache/`); those are
//! the system's, outside this test's reach, and are left as they are.
//!
//! Predicting through CoreML also uses Metal's shader cache, which for an
//! executable without a bundle is one directory per user
//! (`$(getconf DARWIN_USER_CACHE_DIR)com.apple.metal/`), shared by every
//! such process. One of these tests crashed in that cache's code during a
//! whole run (SIGBUS, 2026-12-29); the likely cause is two such processes
//! on the cache at once, so nextest runs this binary's tests one at a time
//! (the `coreml` test group in `.config/nextest.toml`). A built tool or
//! another checkout's test binary that predicts through CoreML at the same
//! moment still shares that cache.
//!
//! Not run by ADR-0007's telemetry job, which runs three named tests of
//! `spike_inference` under an empty home and cache.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

#[expect(dead_code, reason = "this binary uses only the library path")]
mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use common::library_path;
use garim_vision::runtime::{OnnxRuntime, onnx_runtime};
use garim_vision::{MulticlassSegmenter, Provider, SegmenterKind, SegmenterLoadError};

const LEN: usize = SegmenterKind::Multiclass.len();
const INPUT_LEN: usize = SegmenterKind::Multiclass.input_len();

fn runtime() -> &'static OnnxRuntime {
    onnx_runtime(&library_path()).unwrap()
}

fn bundled_model() -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../models/selfie_multiclass/selfie_multiclass_256x256.onnx");
    std::fs::read(path).unwrap()
}

/// A cache directory of the test's own, removed on drop.
struct Cache(PathBuf);

impl Cache {
    fn new(name: &str) -> Cache {
        let path =
            std::env::temp_dir().join(format!("garim-coreml-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Cache(path)
    }

    /// The names directly under the directory.
    fn entries(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Every path under the directory with its modification time.
    fn snapshot(&self) -> BTreeMap<PathBuf, SystemTime> {
        let mut seen = BTreeMap::new();
        let mut pending = vec![self.0.clone()];
        while let Some(dir) = pending.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let entry = entry.unwrap();
                let meta = std::fs::symlink_metadata(entry.path()).unwrap();
                if meta.is_dir() {
                    pending.push(entry.path());
                }
                seen.insert(entry.path(), meta.modified().unwrap());
            }
        }
        seen
    }
}

impl Drop for Cache {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A CoreML segmenter over `model`, prepared; `None`, with the reason
/// printed, where the session does not build. Any other failure fails.
#[expect(
    clippy::print_stdout,
    reason = "a skipped test says why, in the test's own output"
)]
fn on_coreml(model: &[u8], cache: &Cache, test: &str) -> Option<MulticlassSegmenter> {
    match MulticlassSegmenter::new(runtime(), model, Provider::CoreMl { cache: &cache.0 }) {
        Ok(mut segmenter) => {
            segmenter.prepare().unwrap();
            Some(segmenter)
        }
        Err(SegmenterLoadError::Session(error)) => {
            let required = coreml_required(std::env::var_os("GARIM_REQUIRE_COREML"));
            if let Err(failure) = unbuilt(&error.to_string(), required) {
                panic!("{test}: {failure}");
            }
            println!("{test}: skipped: the CoreML session did not build here: {error}");
            None
        }
        Err(error) => panic!("{test}: {error:?}"),
    }
}

/// Whether the CoreML tests must run: `GARIM_REQUIRE_COREML` is exactly
/// `1` (CI's macOS job sets it, so a skip there cannot pass unseen).
fn coreml_required(value: Option<std::ffi::OsString>) -> bool {
    value.as_deref() == Some(std::ffi::OsStr::new("1"))
}

/// What a session that did not build means: a skip (`Ok`) unless CoreML is
/// `required`, then a failure that says why.
fn unbuilt(error: &str, required: bool) -> Result<(), String> {
    if required {
        Err(format!(
            "GARIM_REQUIRE_COREML=1 and the CoreML session did not build: {error}"
        ))
    } else {
        Ok(())
    }
}

/// `GARIM_REQUIRE_COREML=1` turns a skip into a failure: the switch reads
/// exactly `1`, and an unbuilt session is then a failure, else a skip.
#[test]
fn a_required_coreml_that_does_not_build_fails() {
    for (value, required) in [
        (Some("1"), true),
        (Some("0"), false),
        (Some(""), false),
        (Some(" 1"), false),
        (None, false),
    ] {
        assert_eq!(
            coreml_required(value.map(std::ffi::OsString::from)),
            required,
            "{value:?}"
        );
    }
    assert!(unbuilt("no provider", true).is_err());
    assert_eq!(unbuilt("no provider", false), Ok(()));
}

/// One event `garim_vision` sent: its level, its message, and each other
/// field's name and `Debug` value.
type Recorded = (tracing::Level, String, Vec<(String, String)>);

/// Records the events whose target begins with `garim_vision`; `ort`'s own
/// events (its `tracing` feature is on) are left out. `enabled` takes
/// everything, so the product's callsites behave as without it.
struct Recorder(std::sync::Arc<std::sync::Mutex<Vec<Recorded>>>);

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

/// What `garim_vision` logs while `make` runs. The runtime is initialised
/// before, so its own line is not counted.
fn logged_while(make: impl FnOnce()) -> Vec<Recorded> {
    runtime();
    let events = std::sync::Arc::default();
    let recorder = Recorder(std::sync::Arc::clone(&events));
    tracing::subscriber::with_default(recorder, make);
    std::mem::take(&mut *events.lock().unwrap())
}

/// Only a session made with the CoreML provider says so: the log then shows
/// where the background model runs.
#[test]
fn a_session_says_which_provider_only_for_coreml() {
    let model = bundled_model();
    let on_cpu = logged_while(|| {
        MulticlassSegmenter::new(runtime(), &model, Provider::Cpu).unwrap();
    });
    assert_eq!(on_cpu, []);
    let cache = Cache::new("provider-line");
    let mut built = None;
    let on_core_ml = logged_while(|| built = on_coreml(&model, &cache, "provider line"));
    if built.is_none() {
        // A CoreML session that did not build says nothing.
        assert_eq!(on_core_ml, []);
        return;
    }
    let line = "an inference session was made with the CoreML provider";
    assert_eq!(
        on_core_ml,
        [(tracing::Level::INFO, line.to_owned(), Vec::new())]
    );
}

/// Distinct values in [-1, 1), as `segmenter_input_for` writes them.
fn ramp() -> Vec<f32> {
    (0..INPUT_LEN)
        .map(|k| (k % 1000) as f32 / 500.0 - 1.0)
        .collect()
}

#[test]
fn a_coreml_session_builds_for_the_bundled_model_or_errors() {
    let cache = Cache::new("builds");
    let Some(mut segmenter) = on_coreml(&bundled_model(), &cache, "builds") else {
        return;
    };
    let mut person = vec![f32::NAN; LEN];
    segmenter.run(&vec![0.0; INPUT_LEN], &mut person).unwrap();
    assert!(
        person.iter().all(|w| (0.0..=1.0).contains(w)),
        "a weight outside [0, 1] or not finite"
    );
}

#[test]
fn the_coreml_output_equals_the_cpu_output() {
    let model = bundled_model();
    let cache = Cache::new("equals");
    let Some(mut coreml) = on_coreml(&model, &cache, "equals") else {
        return;
    };
    let mut cpu = MulticlassSegmenter::new(runtime(), &model, Provider::Cpu).unwrap();
    let input = ramp();
    let (mut on_coreml, mut on_cpu) = (vec![f32::NAN; LEN], vec![f32::NAN; LEN]);
    coreml.run(&input, &mut on_coreml).unwrap();
    cpu.run(&input, &mut on_cpu).unwrap();
    let worst = on_coreml
        .iter()
        .zip(&on_cpu)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0_f32, f32::max);
    assert!(worst <= 0.02, "the largest difference is {worst}");
}

/// Both segmenters may be handed from the thread that built them to
/// another (the background effect's preparation worker builds the
/// multiclass one and the matte thread runs it). A compile-time fact.
#[test]
fn segmenters_are_send() {
    fn send<T: Send>() {}
    send::<MulticlassSegmenter>();
    send::<garim_vision::Segmenter>();
}

/// A CoreML session built and prepared on one thread runs on another, and
/// gives what a session built and run on one thread gives (within the
/// tolerance of `the_coreml_output_equals_the_cpu_output`), three runs in a
/// row. Each session has a cache directory of its own.
#[test]
fn a_multiclass_session_prepared_on_one_thread_runs_on_another() {
    let model = bundled_model();
    let (moved_cache, here_cache) = (Cache::new("moved"), Cache::new("here"));
    let moved = std::thread::scope(|scope| {
        scope
            .spawn(|| on_coreml(&model, &moved_cache, "prepared on one thread"))
            .join()
            .unwrap()
    });
    let Some(mut moved) = moved else {
        return;
    };
    let Some(mut here) = on_coreml(&model, &here_cache, "built and run on one thread") else {
        return;
    };
    let input = ramp();
    for run in 0..3 {
        let (mut on_moved, mut on_here) = (vec![f32::NAN; LEN], vec![f32::NAN; LEN]);
        moved.run(&input, &mut on_moved).unwrap();
        here.run(&input, &mut on_here).unwrap();
        let worst = on_moved
            .iter()
            .zip(&on_here)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        println!("run {run}: the largest difference is {worst}");
        assert!(
            worst <= 0.02,
            "run {run}: the largest difference is {worst}"
        );
    }
}

/// An implementation that never hands the directory to the runtime leaves
/// it empty after the first build and fails here.
#[test]
fn the_first_build_writes_one_entry_into_the_cache_directory_and_a_second_build_writes_nothing() {
    let model = bundled_model();
    let cache = Cache::new("one-entry");
    let Some(first) = on_coreml(&model, &cache, "one entry") else {
        return;
    };
    drop(first);
    assert_eq!(cache.entries().len(), 1, "{:?}", cache.entries());
    let before = cache.snapshot();
    let second = on_coreml(&model, &cache, "one entry, second build").unwrap();
    drop(second);
    assert_eq!(cache.snapshot(), before);
}

/// The runtime keys its cache by the tensors' names (the addendum's
/// measurement C): two models of the same names and other weights must
/// each run their own, which a directory per model gives.
#[test]
fn two_models_with_the_same_tensor_names_each_run_their_own_weights() {
    let factors = [1.0_f32, -2.0];
    let caches = [Cache::new("weights-a"), Cache::new("weights-b")];
    let input = ramp();
    for (factor, cache) in factors.into_iter().zip(&caches) {
        let model = scaled_fixture(factor);
        let note = "two models (CoreML may not build this synthetic graph; \
                    the claim then rests on the recorded measurement)";
        let Some(mut segmenter) = on_coreml(&model, cache, note) else {
            return;
        };
        let mut person = vec![f32::NAN; LEN];
        segmenter.run(&input, &mut person).unwrap();
        for (p, rgb) in person.iter().zip(input.as_chunks::<3>().0) {
            let want = scaled_weight(rgb, factor);
            assert!(
                (f64::from(*p) - want).abs() < 1e-4,
                "factor {factor}: {p} against {want}"
            );
        }
    }
    for cache in &caches {
        assert_eq!(cache.entries().len(), 1, "{:?}", cache.entries());
    }
}

/// A path that is not UTF-8 cannot be handed to the runtime as given, and
/// is refused rather than changed into another directory. Unix only:
/// `std::os::unix` is how this test file builds such a path (the crate's
/// source names no `std::os::unix`). It proves the refusal on macOS only:
/// elsewhere the CoreML provider fails to register either way.
#[cfg(unix)]
#[test]
fn a_cache_path_that_is_not_utf8_is_refused() {
    use std::os::unix::ffi::OsStrExt;
    let path = std::env::temp_dir().join(std::ffi::OsStr::from_bytes(b"garim-\xff-coreml"));
    let built = MulticlassSegmenter::new(
        runtime(),
        &scaled_fixture(1.0),
        Provider::CoreMl { cache: &path },
    );
    assert!(
        matches!(built, Err(SegmenterLoadError::Session(_))),
        "{:?}",
        built.err()
    );
    assert!(!path.exists());
}

// A protobuf writer for the one synthetic model below: just the wire
// format's varint and length-delimited fields that ONNX's messages use.

fn varint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn field_varint(out: &mut Vec<u8>, field: u64, value: u64) {
    varint(out, field << 3);
    varint(out, value);
}

fn field_bytes(out: &mut Vec<u8>, field: u64, bytes: &[u8]) {
    varint(out, (field << 3) | 2);
    varint(out, bytes.len() as u64);
    out.extend_from_slice(bytes);
}

/// ValueInfoProto: `name`, f32 (elem_type 1) of the fixed `dims`.
fn value_info(name: &str, dims: &[u64]) -> Vec<u8> {
    let mut shape = Vec::new();
    for &dim in dims {
        let mut dimension = Vec::new();
        field_varint(&mut dimension, 1, dim);
        field_bytes(&mut shape, 1, &dimension);
    }
    let mut tensor = Vec::new();
    field_varint(&mut tensor, 1, 1);
    field_bytes(&mut tensor, 2, &shape);
    let mut type_proto = Vec::new();
    field_bytes(&mut type_proto, 1, &tensor);
    let mut info = Vec::new();
    field_bytes(&mut info, 1, name.as_bytes());
    field_bytes(&mut info, 2, &type_proto);
    info
}

/// NodeProto: `op_type` over `inputs` into `output`, with an optional INT
/// attribute (AttributeProto type 2).
fn node(op_type: &str, inputs: &[&str], output: &str, attribute: Option<(&str, u64)>) -> Vec<u8> {
    let mut node = Vec::new();
    for input in inputs {
        field_bytes(&mut node, 1, input.as_bytes());
    }
    field_bytes(&mut node, 2, output.as_bytes());
    field_bytes(&mut node, 4, op_type.as_bytes());
    if let Some((name, value)) = attribute {
        let mut attr = Vec::new();
        field_bytes(&mut attr, 1, name.as_bytes());
        field_varint(&mut attr, 3, value);
        field_varint(&mut attr, 20, 2);
        field_bytes(&mut node, 5, &attr);
    }
    node
}

/// The synthetic model `Concat(input_29, Mul(input_29, c), axis = 3)`
/// with the multiclass model's names and shapes (`input_29` f32
/// `[1, 256, 256, 3]`, `Identity` f32 `[1, 256, 256, 6]`) and one weight,
/// the scalar initializer `c = factor`: two of these differ in their weight
/// only. ONNX IR version 8, opset 18. Built here in code and never written
/// to disk (`tests/fixtures/SOURCES.md`).
fn scaled_fixture(factor: f32) -> Vec<u8> {
    let mut weight = Vec::new();
    field_varint(&mut weight, 2, 1);
    field_bytes(&mut weight, 4, &factor.to_le_bytes());
    field_bytes(&mut weight, 8, b"c");
    let mut graph = Vec::new();
    field_bytes(
        &mut graph,
        1,
        &node("Mul", &["input_29", "c"], "scaled", None),
    );
    let concat = node(
        "Concat",
        &["input_29", "scaled"],
        "Identity",
        Some(("axis", 3)),
    );
    field_bytes(&mut graph, 1, &concat);
    field_bytes(&mut graph, 2, b"multiclass_scaled_fixture");
    field_bytes(&mut graph, 5, &weight);
    field_bytes(&mut graph, 11, &value_info("input_29", &[1, 256, 256, 3]));
    field_bytes(&mut graph, 12, &value_info("Identity", &[1, 256, 256, 6]));
    let mut opset = Vec::new();
    field_bytes(&mut opset, 1, b"");
    field_varint(&mut opset, 2, 18);
    let mut model = Vec::new();
    field_varint(&mut model, 1, 8);
    field_bytes(&mut model, 7, &graph);
    field_bytes(&mut model, 8, &opset);
    model
}

/// The fixture is the graph it says: on the CPU provider its weights are
/// the formula's, so a CoreML skip above never hides a broken fixture.
#[test]
fn the_scaled_fixture_runs_on_the_cpu_as_described() {
    let input = ramp();
    for factor in [1.0_f32, -2.0] {
        let mut segmenter =
            MulticlassSegmenter::new(runtime(), &scaled_fixture(factor), Provider::Cpu).unwrap();
        let mut person = vec![f32::NAN; LEN];
        segmenter.run(&input, &mut person).unwrap();
        for (p, rgb) in person.iter().zip(input.as_chunks::<3>().0) {
            let want = scaled_weight(rgb, factor);
            assert!(
                (f64::from(*p) - want).abs() < 1e-5,
                "{factor}: {p} against {want}"
            );
        }
    }
}

/// The scaled fixture's person weight for one pixel: the logits are R, G,
/// B and then R, G, B times `factor`; background is the first.
fn scaled_weight(rgb: &[f32; 3], factor: f32) -> f64 {
    let scaled = rgb.map(|v| v * factor);
    let total: f64 = rgb.iter().chain(&scaled).map(|&l| f64::from(l).exp()).sum();
    1.0 - f64::from(rgb[0]).exp() / total
}
