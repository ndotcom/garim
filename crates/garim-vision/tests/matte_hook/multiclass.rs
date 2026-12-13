// SPDX-License-Identifier: GPL-3.0-or-later
//! The multiclass segmenter (`garim_vision::MulticlassSegmenter`) against
//! the ONNX Runtime library CI fetches, with a synthetic model of the
//! multiclass model's names and shapes whose six logits a pixel are its
//! R, G, B twice. The real model is not used here.

use garim_core::Recovery;
use garim_vision::{
    MulticlassSegmenter, Provider, SegmenterKind, SegmenterLoadError, segmenter_input_for,
};

use super::common::{frame_at, model_bytes, uniform};
use super::{MATTE_FIXTURE, UNTOUCHED, allocations_in, mark_run, runtime, segment_error};

/// A synthetic model with exactly the multiclass model's input and output:
/// `input_29` f32 `[1, 256, 256, 3]` and `Identity` f32 `[1, 256, 256, 6]`,
/// one `Concat` node of the input with itself on axis 3, so the six logits
/// of a pixel are its R, G, B, R, G, B. No weights. Garim's own work, under
/// the repository's licence; recorded in `tests/fixtures/SOURCES.md` with
/// how it was made and its SHA-256
/// (`95fbbd034abec1a7aee05f154cf6ab4a4e812af7d129ad576c4a910a299d883a`,
/// provenance only: the tests check behaviour, not the hash). Encoded by
/// hand in protobuf's wire format, meant to equal what the Python package
/// `onnx` would write for this graph (opset 18, IR version 8); that is not
/// checked: the tests run the model and check its output.
///
/// ```python
/// from onnx import TensorProto, helper as h
/// graph = h.make_graph(
///     [h.make_node("Concat", ["input_29", "input_29"], ["Identity"], axis=3)],
///     "multiclass_fixture",
///     [h.make_tensor_value_info("input_29", TensorProto.FLOAT, [1, 256, 256, 3])],
///     [h.make_tensor_value_info("Identity", TensorProto.FLOAT, [1, 256, 256, 6])])
/// model = h.make_model(graph, opset_imports=[h.make_opsetid("", 18)], ir_version=8)
/// ```
///
/// The bytes are this constant only, with no copy on disk.
const MULTICLASS_FIXTURE: [u8; 160] = [
    0x08, 0x08, 0x3a, 0x95, 0x01, 0x0a, 0x33, 0x0a, 0x08, 0x69, 0x6e, 0x70, 0x75, 0x74, 0x5f, 0x32,
    0x39, 0x0a, 0x08, 0x69, 0x6e, 0x70, 0x75, 0x74, 0x5f, 0x32, 0x39, 0x12, 0x08, 0x49, 0x64, 0x65,
    0x6e, 0x74, 0x69, 0x74, 0x79, 0x22, 0x06, 0x43, 0x6f, 0x6e, 0x63, 0x61, 0x74, 0x2a, 0x0b, 0x0a,
    0x04, 0x61, 0x78, 0x69, 0x73, 0x18, 0x03, 0xa0, 0x01, 0x02, 0x12, 0x12, 0x6d, 0x75, 0x6c, 0x74,
    0x69, 0x63, 0x6c, 0x61, 0x73, 0x73, 0x5f, 0x66, 0x69, 0x78, 0x74, 0x75, 0x72, 0x65, 0x5a, 0x24,
    0x0a, 0x08, 0x69, 0x6e, 0x70, 0x75, 0x74, 0x5f, 0x32, 0x39, 0x12, 0x18, 0x0a, 0x16, 0x08, 0x01,
    0x12, 0x12, 0x0a, 0x02, 0x08, 0x01, 0x0a, 0x03, 0x08, 0x80, 0x02, 0x0a, 0x03, 0x08, 0x80, 0x02,
    0x0a, 0x02, 0x08, 0x03, 0x62, 0x24, 0x0a, 0x08, 0x49, 0x64, 0x65, 0x6e, 0x74, 0x69, 0x74, 0x79,
    0x12, 0x18, 0x0a, 0x16, 0x08, 0x01, 0x12, 0x12, 0x0a, 0x02, 0x08, 0x01, 0x0a, 0x03, 0x08, 0x80,
    0x02, 0x0a, 0x03, 0x08, 0x80, 0x02, 0x0a, 0x02, 0x08, 0x06, 0x42, 0x04, 0x0a, 0x00, 0x10, 0x12,
];

/// The output's channel count (6) in [`MULTICLASS_FIXTURE`].
const OUTPUT_CHANNELS_AT: usize = 153;
/// The two bytes of the input's and of the output's height (256 as the
/// varint `80 02`).
const INPUT_HEIGHT_AT: usize = 105;
const OUTPUT_HEIGHT_AT: usize = 143;

const LEN: usize = SegmenterKind::Multiclass.len();
const INPUT_LEN: usize = SegmenterKind::Multiclass.input_len();

/// The fixture with `(at, from, to)` byte changes, each checked against the
/// byte it replaces so a shifted offset fails loudly.
fn patched(changes: &[(usize, u8, u8)]) -> Vec<u8> {
    let mut bytes = MULTICLASS_FIXTURE.to_vec();
    for &(at, from, to) in changes {
        assert_eq!(bytes[at], from, "byte {at}");
        bytes[at] = to;
    }
    bytes
}

fn load(model: &[u8]) -> Result<MulticlassSegmenter, SegmenterLoadError> {
    MulticlassSegmenter::new(runtime(), model, Provider::Cpu)
}

fn segmenter() -> MulticlassSegmenter {
    load(&MULTICLASS_FIXTURE).unwrap()
}

/// An input whose values are distinct numbers in [-1, 1).
fn ramp() -> Vec<f32> {
    (0..INPUT_LEN)
        .map(|k| (k % 1000) as f32 / 500.0 - 1.0)
        .collect()
}

#[test]
fn multiclass_segmenter_refuses_a_model_of_another_shape() {
    let five = patched(&[(OUTPUT_CHANNELS_AT, 6, 5)]);
    let seven = patched(&[(OUTPUT_CHANNELS_AT, 6, 7)]);
    // 144 is the varint `90 01`, as long as 256's `80 02`.
    let landscape_sized = patched(&[
        (INPUT_HEIGHT_AT, 0x80, 0x90),
        (INPUT_HEIGHT_AT + 1, 0x02, 0x01),
        (OUTPUT_HEIGHT_AT, 0x80, 0x90),
        (OUTPUT_HEIGHT_AT + 1, 0x02, 0x01),
    ]);
    let models = [
        ("five channels", five),
        ("seven channels", seven),
        ("256 x 144", landscape_sized),
        ("the landscape fixture", MATTE_FIXTURE.to_vec()),
        ("YuNet", model_bytes()),
    ];
    for (name, bytes) in models {
        let refused = load(&bytes).err();
        assert!(
            matches!(refused, Some(SegmenterLoadError::UnexpectedModel)),
            "{name}: {refused:?}"
        );
    }
    let refused = load(&MULTICLASS_FIXTURE[..100]).err();
    assert!(
        matches!(refused, Some(SegmenterLoadError::Session(_))),
        "truncated: {refused:?}"
    );
}

#[test]
fn the_fixture_multiclass_model_gives_the_expected_weights() {
    let input = ramp();
    let mut person = vec![UNTOUCHED; LEN];
    segmenter().run(&input, &mut person).unwrap();
    for (p, rgb) in person.iter().zip(input.as_chunks::<3>().0) {
        let exp = rgb.iter().map(|&v| f64::from(v).exp());
        let want = 1.0 - f64::from(rgb[0]).exp() / (2.0 * exp.sum::<f64>());
        assert!((f64::from(*p) - want).abs() < 1e-6, "{p} against {want}");
    }
}

/// The background is the model's channel 0: a pixel of R = 1 gives the
/// logits [1, 0, 0, 1, 0, 0] and one of G = 1 gives [0, 1, 0, 0, 1, 0],
/// so a reduction that took channel 1, 2, 4 or 5 as background fails one
/// of the two. Channel 3 cannot be told from channel 0 with this fixture:
/// both are R.
#[test]
fn the_fixture_multiclass_weight_reads_channel_zero_as_background() {
    let mut input = vec![0.0; INPUT_LEN];
    input[0] = 1.0;
    input[4] = 1.0;
    let mut person = vec![UNTOUCHED; LEN];
    segmenter().run(&input, &mut person).unwrap();
    let e = std::f32::consts::E;
    let red = 1.0 - e / (2.0 * e + 4.0);
    let green = 1.0 - 1.0 / (2.0 * e + 4.0);
    assert!(
        (person[0] - red).abs() < 1e-6,
        "R = 1: {} against {red}",
        person[0]
    );
    assert!(
        (person[1] - green).abs() < 1e-6,
        "G = 1: {} against {green}",
        person[1]
    );
}

#[test]
fn a_run_error_leaves_the_output_and_is_retry() {
    let mut segmenter = segmenter();
    let input = ramp();
    let mut person = vec![UNTOUCHED; LEN];
    segmenter.terminate_next_run().unwrap();
    let retry = Err(segment_error(Recovery::Retry));
    assert_eq!(segmenter.run(&input, &mut person), retry);
    assert!(person.iter().all(|&p| p == UNTOUCHED), "terminated");
    for len in [0, INPUT_LEN - 1, INPUT_LEN + 1] {
        assert_eq!(
            segmenter.run(&vec![0.0; len], &mut person),
            retry,
            "input {len}"
        );
    }
    for len in [0, LEN - 1, LEN + 1] {
        let mut short = vec![UNTOUCHED; len];
        assert_eq!(segmenter.run(&input, &mut short), retry, "output {len}");
        assert!(short.iter().all(|&p| p == UNTOUCHED), "output {len}");
    }
    assert!(person.iter().all(|&p| p == UNTOUCHED), "lengths");
    // The terminate flag was cleared by the failed run: the next succeeds.
    assert_eq!(segmenter.run(&input, &mut person), Ok(()));
}

/// The model copies its input into the logits, so a value that is not
/// finite fed in comes out as a logit that is not finite.
#[test]
fn a_non_finite_logit_from_the_model_is_retry_and_leaves_the_output() {
    let mut segmenter = segmenter();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let mut input = ramp();
        input[3 * 1000 + 1] = bad;
        let mut person = vec![UNTOUCHED; LEN];
        assert_eq!(
            segmenter.run(&input, &mut person),
            Err(segment_error(Recovery::Retry)),
            "{bad}"
        );
        assert!(person.iter().all(|&p| p == UNTOUCHED), "{bad}");
    }
    let mut person = vec![UNTOUCHED; LEN];
    assert_eq!(segmenter.run(&ramp(), &mut person), Ok(()));
}

#[test]
fn multiclass_segmenter_is_restart_after_a_failed_reset() {
    let mut segmenter = segmenter();
    let (input, mut person) = (ramp(), vec![UNTOUCHED; LEN]);
    segmenter.fail_next_reset();
    segmenter.terminate_next_run().unwrap();
    let restart = Err(segment_error(Recovery::Restart));
    assert_eq!(segmenter.run(&input, &mut person), restart);
    assert_eq!(segmenter.run(&input, &mut person), restart);
    assert_eq!(segmenter.prepare(), restart);
    assert!(person.iter().all(|&p| p == UNTOUCHED));
}

#[test]
fn prepare_runs_once_and_leaves_the_segmenter_usable() {
    let mut segmenter = segmenter();
    assert_eq!(segmenter.prepare(), Ok(()));
    let input = ramp();
    let mut person = vec![UNTOUCHED; LEN];
    assert_eq!(segmenter.run(&input, &mut person), Ok(()));
    segmenter.terminate_next_run().unwrap();
    assert_eq!(segmenter.prepare(), Err(segment_error(Recovery::Retry)));
}

/// As the landscape segmenter's: inside `run_with_options`, nothing on the
/// Rust heap with one pre-allocated output (`ORT_PER_MATTE_RUN`).
#[test]
fn multiclass_run_allocates_nothing_outside_the_run() {
    let mut runner = segmenter();
    runner.set_around_run(mark_run);
    let grey = uniform(128, (1280, 720));
    let kind = SegmenterKind::Multiclass;
    let mut input = vec![0.0; INPUT_LEN];
    let mut person = vec![0.0; LEN];
    // Warm-up: the first run sizes whatever is lazily sized.
    assert!(segmenter_input_for(kind, &frame_at(&grey, 0), &mut input));
    runner.run(&input, &mut person).unwrap();

    for millis in 1..=3 {
        let frame = frame_at(&grey, millis * 33);
        let [around, inside] = allocations_in(|| {
            assert!(segmenter_input_for(kind, &frame, &mut input));
            assert_eq!(runner.run(&input, &mut person), Ok(()));
        });
        assert_eq!(around, 0, "the input and the run's surroundings");
        assert_eq!(inside, super::ORT_PER_MATTE_RUN, "the run");
    }
}
