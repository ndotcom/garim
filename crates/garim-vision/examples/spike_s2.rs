// SPDX-License-Identifier: GPL-3.0-or-later
//! Spike S2 measurement tool: times one YuNet file in ONNX Runtime and in
//! `tract` on a synthetic 640x640 input, with one thread each.
//!
//! Usage: `cargo run --release -p garim-vision --example spike_s2 --
//! <absolute ONNX Runtime library path> <model path>`. Prints the load time,
//! then the median and worst of 50 timed runs after 5 warm-ups.
//!
//! Delete this file when track A2's criterion benchmarks exist.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use garim_vision::runtime::onnx_runtime;
use ort::session::Session;
use tract_onnx::prelude::*;

const SIDE: usize = 640;
const WARM_UPS: usize = 5;
const TIMED_RUNS: usize = 50;

/// The same fixed pseudo-random picture as `tests/spike_inference.rs`.
fn synthetic_input() -> Vec<f32> {
    let mut state: u32 = 0x6761_7269;
    (0..3 * SIDE * SIDE)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f32::from((state >> 24) as u8)
        })
        .collect()
}

/// Median and worst of `run`'s timed calls after the warm-ups.
fn time_runs(mut run: impl FnMut() -> anyhow::Result<()>) -> anyhow::Result<(Duration, Duration)> {
    for _ in 0..WARM_UPS {
        run()?;
    }
    let mut times = Vec::with_capacity(TIMED_RUNS);
    for _ in 0..TIMED_RUNS {
        let start = Instant::now();
        run()?;
        times.push(start.elapsed());
    }
    times.sort_unstable();
    Ok((times[TIMED_RUNS / 2], times[TIMED_RUNS - 1]))
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.0
}

#[expect(
    clippy::print_stdout,
    reason = "a measurement tool that prints its result"
)]
fn report(runtime: &str, load: Duration, (median, worst): (Duration, Duration)) {
    println!(
        "{runtime}: load {:.1} ms, median {:.2} ms, worst {:.2} ms ({TIMED_RUNS} runs)",
        milliseconds(load),
        milliseconds(median),
        milliseconds(worst)
    );
}

fn measure_ort(library: &Path, model: &Path) -> anyhow::Result<()> {
    let start = Instant::now();
    let runtime = onnx_runtime(library).context("initialising ONNX Runtime")?;
    let mut session = Session::builder(runtime.environment())?
        .with_intra_threads(1)
        .map_err(ort::Error::<()>::from)?
        .commit_from_file(model)?;
    let load = start.elapsed();
    // Built once, as `tract`'s input is, so neither timing includes a copy.
    let input = ort::value::Tensor::from_array(([1_usize, 3, SIDE, SIDE], synthetic_input()))?;
    let times = time_runs(|| {
        session.run(ort::inputs!["input" => &input])?;
        Ok(())
    })?;
    report("ort", load, times);
    Ok(())
}

fn measure_tract(model: &Path) -> anyhow::Result<()> {
    let start = Instant::now();
    let plan = tract_onnx::onnx()
        .model_for_path(model)?
        .with_input_fact(0, f32::fact([1, 3, SIDE, SIDE]).into())?
        .into_optimized()?
        .into_runnable()?;
    let load = start.elapsed();
    let input: TValue = Tensor::from_shape(&[1, 3, SIDE, SIDE], &synthetic_input())?.into();
    let times = time_runs(|| {
        plan.run(tvec!(input.clone()))?;
        Ok(())
    })?;
    report("tract", load, times);
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let arguments: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let [library, model] = arguments.as_slice() else {
        bail!("usage: spike_s2 <absolute ONNX Runtime library path> <model path>");
    };
    measure_ort(library, model)?;
    measure_tract(model)
}
