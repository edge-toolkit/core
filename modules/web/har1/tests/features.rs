//! Native checks for sensor-unit conversion and model feature preparation.
#![cfg(test)]
#![expect(
    clippy::default_numeric_fallback,
    clippy::float_cmp,
    reason = "test code: inline f64 sensor fixtures are intentional, and each is compared exactly against its result",
)]

use std::collections::VecDeque;

use et_ws_har1::{degrees_to_radians, flatten_samples, format_number, to_g};
use pretty_assertions::assert_eq;
const FEATURE_COUNT: usize = 8;

#[test]
fn gravity_and_rotation_conversions_handle_positive_negative_and_zero() {
    assert_eq!(to_g(0.0), 0.0);
    assert!((to_g(9.80665) - 1.0).abs() < 1e-6);
    assert!((to_g(-9.80665) + 1.0).abs() < 1e-6);

    assert_eq!(degrees_to_radians(0.0), 0.0);
    assert!((degrees_to_radians(180.0) - std::f64::consts::PI).abs() < 1e-6);
    assert!((degrees_to_radians(-90.0) + std::f64::consts::FRAC_PI_2).abs() < 1e-6);
}

#[test]
fn large_finite_angles_do_not_overflow_during_conversion() {
    for degrees in [1e308, -1e308] {
        let radians = degrees_to_radians(degrees);
        assert!(radians.is_finite());
        assert!((radians / degrees - std::f64::consts::PI / 180.0).abs() < 1e-15);
    }
}

#[test]
fn flatten_samples_preserves_sample_order_and_feature_order() {
    let mut samples = VecDeque::new();
    let first = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0];
    let second = [10.0, 11.0, 12.0, 13.0, 14.0, 15.0, 16.0, 17.0];
    samples.push_back(first);
    samples.push_back(second);

    let flattened = flatten_samples(&samples);

    assert_eq!(flattened.len(), 2 * FEATURE_COUNT);
    assert_eq!(&flattened[..FEATURE_COUNT], &first);
    assert_eq!(&flattened[FEATURE_COUNT..], &second);
}

#[test]
fn flatten_samples_handles_empty_buffer() {
    let samples = VecDeque::new();

    assert_eq!(flatten_samples(&samples), Vec::<f32>::new());
}

#[test]
fn format_number_rejects_non_finite_values() {
    assert_eq!(format_number(12.3456, 2), "12.35");
    assert_eq!(format_number(f64::NAN, 2), "n/a");
    assert_eq!(format_number(f64::INFINITY, 2), "n/a");
}
