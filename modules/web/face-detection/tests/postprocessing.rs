//! Pure `RetinaFace` decoding, probability and suppression behaviour.
#![cfg(test)]
#![expect(
    clippy::default_numeric_fallback,
    clippy::float_cmp,
    reason = "test code: inline f64 fixtures are intentional, and each is compared exactly against what it must equal",
)]

use et_ws_face_detection::{
    Detection, apply_nms, build_retinaface_priors, clamp, compute_iou, decode_retinaface_box,
    decode_retinaface_landmarks, landmark_color, softmax,
};
use pretty_assertions::assert_eq;

const INPUT_HEIGHT: f64 = 608.0;
const INPUT_WIDTH: f64 = 640.0;

#[test]
fn clamp_bounds_values() {
    assert_eq!(clamp(5.0, 0.0, 10.0), 5.0);
    assert_eq!(clamp(0.0, 0.0, 10.0), 0.0);
    assert_eq!(clamp(10.0, 0.0, 10.0), 10.0);
    assert_eq!(clamp(-1.0, 0.0, 10.0), 0.0);
    assert_eq!(clamp(11.0, 0.0, 10.0), 10.0);
}

#[test]
fn iou_uses_inclusive_pixel_coordinates() {
    let left = Detection::new(1.0, [0.0, 0.0, 10.0, 10.0]);
    let right = Detection::new(1.0, [5.0, 5.0, 15.0, 15.0]);

    let iou = compute_iou(&left, &right);

    assert!((iou - (36.0 / 206.0)).abs() < 1e-6);
}

#[test]
fn iou_handles_identical_and_non_overlapping_boxes() {
    let left = Detection::new(1.0, [0.0, 0.0, 10.0, 10.0]);
    let identical = Detection::new(1.0, [0.0, 0.0, 10.0, 10.0]);
    let separate = Detection::new(1.0, [20.0, 20.0, 30.0, 30.0]);
    let corner_touching = Detection::new(1.0, [10.0, 10.0, 20.0, 20.0]);

    assert!((compute_iou(&left, &identical) - 1.0).abs() < 1e-6);
    assert_eq!(compute_iou(&left, &separate), 0.0);
    assert!((compute_iou(&left, &corner_touching) - (1.0 / 241.0)).abs() < 1e-6);
}

#[test]
fn nms_keeps_highest_scored_overlapping_box_and_distant_boxes() {
    let detections = vec![
        Detection::new(0.7, [50.0, 50.0, 60.0, 60.0]),
        Detection::new(0.8, [1.0, 1.0, 11.0, 11.0]),
        Detection::new(0.9, [0.0, 0.0, 10.0, 10.0]),
    ];

    let filtered = apply_nms(detections, 0.5);

    assert_eq!(filtered.len(), 2);
    assert_eq!(filtered[0].score(), 0.9);
    assert_eq!(filtered[1].score(), 0.7);
}

#[test]
fn nms_keeps_boxes_when_iou_equals_threshold() {
    let filtered = apply_nms(
        vec![
            Detection::new(0.9, [0.0, 0.0, 10.0, 10.0]),
            Detection::new(0.8, [0.0, 0.0, 10.0, 10.0]),
        ],
        1.0,
    );

    assert_eq!(filtered.len(), 2);
}

#[test]
fn softmax_handles_empty_equal_and_large_values() {
    assert_eq!(softmax(&[]), Vec::<f64>::new());

    let equal = softmax(&[4.0, 4.0, 4.0, 4.0]);
    assert!(equal.iter().all(|value| (*value - 0.25).abs() < 1e-6));

    let large = softmax(&[1000.0, 1001.0]);
    assert_eq!(large.len(), 2);
    assert!(large.iter().all(|value| value.is_finite()));
    assert!((large.iter().sum::<f64>() - 1.0).abs() < 1e-6);
    assert!(large[1] > large[0]);
}

#[test]
fn landmark_colors_distinguish_known_points_and_default_for_unknown_labels() {
    for (label, color) in [
        ("left_eye", "#ff4d4d"),
        ("right_eye", "#4dff88"),
        ("nose", "#ffd24d"),
        ("left_mouth", "#4db8ff"),
        ("right_mouth", "#c86bff"),
        ("unknown", "#fffdfa"),
        ("", "#fffdfa"),
    ] {
        assert_eq!(landmark_color(label), color);
    }
}

#[test]
fn retinaface_prior_count_matches_model_input_shape() {
    let priors = build_retinaface_priors(INPUT_HEIGHT, INPUT_WIDTH);

    assert_eq!(priors.len(), 15_960);
    assert!((priors[0][0] - (4.0 / INPUT_WIDTH)).abs() < 1e-6);
    assert!((priors[0][1] - (4.0 / INPUT_HEIGHT)).abs() < 1e-6);
    assert!((priors[0][2] - (16.0 / INPUT_WIDTH)).abs() < 1e-6);
    assert!((priors[0][3] - (16.0 / INPUT_HEIGHT)).abs() < 1e-6);
}

#[test]
fn retinaface_zero_offsets_decode_to_prior_box() {
    let decoded = decode_retinaface_box([0.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.25, 0.5]);

    assert!((decoded[0] - 0.375).abs() < 1e-6);
    assert!((decoded[1] - 0.25).abs() < 1e-6);
    assert!((decoded[2] - 0.625).abs() < 1e-6);
    assert!((decoded[3] - 0.75).abs() < 1e-6);
}

#[test]
fn retinaface_zero_offsets_decode_landmarks_to_prior_centre() {
    let points = decode_retinaface_landmarks(&[0.0_f32; 10], [0.5, 0.5, 0.25, 0.5]);

    for point in points {
        assert!((point[0] - 0.5).abs() < 1e-6);
        assert!((point[1] - 0.5).abs() < 1e-6);
    }
}

#[test]
fn retinaface_landmarks_apply_offset_variance_and_prior_size() {
    let landm = [1.0_f32, 2.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let points = decode_retinaface_landmarks(&landm, [0.5, 0.5, 0.25, 0.5]);

    assert!((points[0][0] - 0.525).abs() < 1e-6);
    assert!((points[0][1] - 0.6).abs() < 1e-6);
    assert!((points[1][0] - 0.5).abs() < 1e-6);
}
