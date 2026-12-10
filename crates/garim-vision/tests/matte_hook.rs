// SPDX-License-Identifier: GPL-3.0-or-later
//! The matte runner of `garim_vision::hooks` against the ONNX Runtime library
//! CI fetches (`GARIM_ONNXRUNTIME_TEST_LIBRARY`), with a synthetic model of
//! the person matte's names and shapes that returns its input's red channel.
//!
//! This binary also counts allocations (the test-only exception in
//! `rust.md`), in the manner of `tests/alloc.rs`: the fixture's bytes live
//! only here, so the allocation test of the matte hook lives beside them.

#![expect(
    clippy::unwrap_used,
    reason = "setup helpers outside #[test] functions; a failed setup fails the test"
)]

#[expect(
    dead_code,
    reason = "this binary uses only the library path, the frame helpers and YuNet's bytes"
)]
mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use common::{frame_at, library_path, model_bytes, uniform};
use garim_core::{Recovery, Stage, StageError};
use garim_vision::hooks::{MATTE_INPUT_LEN, MATTE_LEN, MatteRunner, matte_input};
use garim_vision::runtime::onnx_runtime;

/// A synthetic model with exactly the person matte's input and output:
/// `input_1` f32 `[1, 144, 256, 3]` and `segment_back` f32
/// `[1, 144, 256, 1]`, one `Slice` node that keeps channel 0 (red) of the
/// input. It has no weights; its three `int64` constants are the slice's
/// start, end and axis. Garim's own work, under the repository's licence;
/// recorded in `tests/fixtures/SOURCES.md` with the recipe, versions and
/// SHA-256 (`2ac25146acfeb385033c48215d0c693c2f0a2e031c9317733566fa8441fa2ca2`,
/// provenance only: the tests check behaviour, not the hash). Made with the
/// Python package `onnx` 1.23.2 (protobuf 7.37.0), opset 18, IR version 8:
///
/// ```python
/// from onnx import TensorProto, helper as h
/// import onnx
/// c = lambda n, v: h.make_tensor(n, TensorProto.INT64, [1], [v])
/// graph = h.make_graph(
///     [h.make_node("Slice", ["input_1", "s", "e", "a"], ["segment_back"])],
///     "matte_fixture",
///     [h.make_tensor_value_info("input_1", TensorProto.FLOAT, [1, 144, 256, 3])],
///     [h.make_tensor_value_info("segment_back", TensorProto.FLOAT, [1, 144, 256, 1])],
///     [c("s", 0), c("e", 1), c("a", 3)])
/// model = h.make_model(graph, opset_imports=[h.make_opsetid("", 18)], ir_version=8)
/// onnx.checker.check_model(model, full_check=True)
/// data = model.SerializeToString()
/// ```
///
/// The bytes are this constant only, with no copy on disk: a constant is
/// not changed by a checkout's line endings, so there is nothing to keep
/// equal.
const MATTE_FIXTURE: [u8; 182] = [
    0x08, 0x08, 0x3a, 0xab, 0x01, 0x0a, 0x27, 0x0a, 0x07, 0x69, 0x6e, 0x70, 0x75, 0x74, 0x5f, 0x31,
    0x0a, 0x01, 0x73, 0x0a, 0x01, 0x65, 0x0a, 0x01, 0x61, 0x12, 0x0c, 0x73, 0x65, 0x67, 0x6d, 0x65,
    0x6e, 0x74, 0x5f, 0x62, 0x61, 0x63, 0x6b, 0x22, 0x05, 0x53, 0x6c, 0x69, 0x63, 0x65, 0x12, 0x0d,
    0x6d, 0x61, 0x74, 0x74, 0x65, 0x5f, 0x66, 0x69, 0x78, 0x74, 0x75, 0x72, 0x65, 0x2a, 0x0a, 0x08,
    0x01, 0x10, 0x07, 0x3a, 0x01, 0x00, 0x42, 0x01, 0x73, 0x2a, 0x0a, 0x08, 0x01, 0x10, 0x07, 0x3a,
    0x01, 0x01, 0x42, 0x01, 0x65, 0x2a, 0x0a, 0x08, 0x01, 0x10, 0x07, 0x3a, 0x01, 0x03, 0x42, 0x01,
    0x61, 0x5a, 0x23, 0x0a, 0x07, 0x69, 0x6e, 0x70, 0x75, 0x74, 0x5f, 0x31, 0x12, 0x18, 0x0a, 0x16,
    0x08, 0x01, 0x12, 0x12, 0x0a, 0x02, 0x08, 0x01, 0x0a, 0x03, 0x08, 0x90, 0x01, 0x0a, 0x03, 0x08,
    0x80, 0x02, 0x0a, 0x02, 0x08, 0x03, 0x62, 0x28, 0x0a, 0x0c, 0x73, 0x65, 0x67, 0x6d, 0x65, 0x6e,
    0x74, 0x5f, 0x62, 0x61, 0x63, 0x6b, 0x12, 0x18, 0x0a, 0x16, 0x08, 0x01, 0x12, 0x12, 0x0a, 0x02,
    0x08, 0x01, 0x0a, 0x03, 0x08, 0x90, 0x01, 0x0a, 0x03, 0x08, 0x80, 0x02, 0x0a, 0x02, 0x08, 0x01,
    0x42, 0x04, 0x0a, 0x00, 0x10, 0x12,
];

fn load(model: &[u8]) -> Result<MatteRunner, StageError> {
    MatteRunner::new(onnx_runtime(&library_path()).unwrap(), model)
}

fn runner() -> MatteRunner {
    load(&MATTE_FIXTURE).unwrap()
}

fn segment_error(recovery: Recovery) -> StageError {
    StageError {
        stage: Stage::Segment,
        recovery,
    }
}

/// An input whose value k is a distinct number in [0, 1]: the red channel of
/// pixel p is value 3 p.
fn ramp() -> Vec<f32> {
    (0..MATTE_INPUT_LEN)
        .map(|k| (k % 1000) as f32 / 1000.0)
        .collect()
}

#[test]
fn the_fixture_model_returns_the_red_channel_of_the_input() {
    let input = ramp();
    let mut matte = vec![-1.0; MATTE_LEN];
    runner().run(&input, &mut matte).unwrap();
    let red: Vec<f32> = input.iter().step_by(3).copied().collect();
    assert_eq!(matte, red);
}

#[test]
fn a_model_with_other_inputs_and_outputs_is_refused_at_load() {
    let refused = load(&model_bytes()).err();
    assert_eq!(refused, Some(segment_error(Recovery::Fatal)));
}

#[test]
fn a_corrupt_model_is_refused_at_load() {
    for bytes in [&MATTE_FIXTURE[..100], b"not a model".as_slice(), &[]] {
        assert_eq!(
            load(bytes).err(),
            Some(segment_error(Recovery::Fatal)),
            "{} bytes",
            bytes.len()
        );
    }
}

#[test]
fn a_terminated_run_is_an_err() {
    let mut runner = runner();
    let (input, mut matte) = (ramp(), vec![0.0; MATTE_LEN]);
    runner.terminate_next_run().unwrap();
    assert_eq!(
        runner.run(&input, &mut matte),
        Err(segment_error(Recovery::Retry))
    );
    // The flag is cleared by the failed run: the next one succeeds.
    assert_eq!(runner.run(&input, &mut matte), Ok(()));
}

#[test]
fn a_non_finite_output_is_an_err() {
    // The model copies the red channel, so a NaN or an infinity fed in
    // comes out.
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut input = ramp();
        input[3 * 1000] = bad;
        let mut matte = vec![0.0; MATTE_LEN];
        assert_eq!(
            runner().run(&input, &mut matte),
            Err(segment_error(Recovery::Retry)),
            "{bad}"
        );
    }
}

#[test]
fn an_input_of_another_length_is_an_err() {
    let mut runner = runner();
    let retry = Err(segment_error(Recovery::Retry));
    let mut matte = vec![0.0; MATTE_LEN];
    for len in [0, MATTE_INPUT_LEN - 1, MATTE_INPUT_LEN + 1] {
        assert_eq!(
            runner.run(&vec![0.0; len], &mut matte),
            retry,
            "input {len}"
        );
    }
    for len in [0, MATTE_LEN - 1, MATTE_LEN + 1] {
        let mut matte = vec![0.0; len];
        assert_eq!(runner.run(&ramp(), &mut matte), retry, "matte {len}");
    }
    assert_eq!(runner.run(&ramp(), &mut matte), Ok(()));
}

#[test]
fn a_failed_reset_breaks_the_runner_and_later_runs_ask_for_a_restart() {
    let mut runner = runner();
    let (input, mut matte) = (ramp(), vec![0.0; MATTE_LEN]);
    runner.fail_next_reset();
    runner.terminate_next_run().unwrap();
    let restart = Err(segment_error(Recovery::Restart));
    assert_eq!(runner.run(&input, &mut matte), restart);
    assert_eq!(runner.run(&input, &mut matte), restart);
}

/// Not counting.
const OFF: usize = 0;
/// Counting Garim's code.
const AROUND_RUN: usize = 1;
/// Counting inside the run call.
const IN_RUN: usize = 2;

thread_local! {
    // `const` initialisation with no destructor: reading or writing them
    // never allocates.
    static SCOPE: Cell<usize> = const { Cell::new(OFF) };
    /// Allocations and reallocations on this thread, per scope.
    static COUNTS: Cell<[usize; 3]> = const { Cell::new([0; 3]) };
}

/// Counts every allocation and reallocation made on this thread into the
/// current scope.
struct Counting;

fn count() {
    let scope = SCOPE.with(Cell::get);
    if scope != OFF {
        COUNTS.with(|c| {
            let mut counts = c.get();
            counts[scope] += 1;
            c.set(counts);
        });
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged, so `System`'s contract is this allocator's; the counting
// touches only const thread-locals without destructors, none of which
// allocates or frees.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::alloc_zeroed`'s contract.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        // SAFETY: the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller upholds `GlobalAlloc::dealloc`'s contract.
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// The runner's hook: the run call is counted in its own scope.
fn mark_run(inside: bool) {
    SCOPE.with(|scope| {
        if scope.get() != OFF {
            scope.set(if inside { IN_RUN } else { AROUND_RUN });
        }
    });
}

/// Allocations and reallocations made by `work` on this thread outside and
/// inside the run.
fn allocations_in(work: impl FnOnce()) -> [usize; 2] {
    let before = COUNTS.with(Cell::get);
    SCOPE.with(|scope| scope.set(AROUND_RUN));
    work();
    SCOPE.with(|scope| scope.set(OFF));
    let after = COUNTS.with(Cell::get);
    [AROUND_RUN, IN_RUN].map(|s| after[s] - before[s])
}

/// Measured with `ort` 2.0.0-rc.15 and one pre-allocated output: inside
/// `run_with_options`, nothing on the Rust heap, as for the landmark model
/// (one output stays within `ort`'s `STACK_SESSION_OUTPUTS = 4`). An `ort`
/// bump that changes this fails here and is reviewed.
const ORT_PER_MATTE_RUN: usize = 0;

#[test]
fn the_matte_hook_allocates_nothing_around_a_run() {
    let mut runner = runner();
    runner.set_around_run(mark_run);
    let grey = uniform(128, (1280, 720));
    let mut input = vec![0.0; MATTE_INPUT_LEN];
    let mut matte = vec![0.0; MATTE_LEN];
    // Warm-up: the first run sizes whatever is lazily sized.
    assert!(matte_input(&frame_at(&grey, 0), &mut input));
    runner.run(&input, &mut matte).unwrap();

    for millis in 1..=3 {
        let frame = frame_at(&grey, millis * 33);
        let [around, inside] = allocations_in(|| {
            assert!(matte_input(&frame, &mut input));
            assert_eq!(runner.run(&input, &mut matte), Ok(()));
        });
        assert_eq!(around, 0, "the input and the run's surroundings");
        assert_eq!(inside, ORT_PER_MATTE_RUN, "the run");
    }
}
