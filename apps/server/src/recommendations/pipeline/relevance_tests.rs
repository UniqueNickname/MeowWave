use super::relevance::*;

#[test]
fn calibration_requires_support_and_spread_and_keeps_zero_distinct_from_missing() {
    let values = [
        0.37, 0.38, 0.39, 0.40, 0.42, 0.45, 0.47, 0.60, 0.75, 0.82, 0.85, 0.90,
    ];
    let spread = ReferenceScale::from_scores(values.to_vec());
    assert!(matches!(spread.classify(Some(0.20)), Evidence::Rejected));
    assert!(matches!(spread.classify(Some(0.82)), Evidence::Supported(v) if v >= 0.7));
    assert!(matches!(spread.classify(None), Evidence::Missing));
    assert!(matches!(spread.classify(Some(0.0)), Evidence::Rejected));
    let sparse = ReferenceScale::from_scores(vec![0.42, 0.45]);
    assert_eq!(sparse.classify(Some(0.0)), Evidence::Weak(0.0));
    assert_eq!(sparse.classify(None), Evidence::Missing);
    let unrelated = ReferenceScale::from_scores(vec![0.01, 0.02, 0.03]);
    assert!(matches!(unrelated.classify(Some(0.03)), Evidence::Weak(_)));
    let contrasted = ReferenceScale::from_scores(vec![0.0, 0.08, 0.80]);
    assert!(matches!(
        contrasted.classify(Some(0.80)),
        Evidence::Supported(_)
    ));
    let narrow = ReferenceScale::from_scores(vec![0.52; 20]);
    assert_ne!(narrow.classify(Some(0.51)), Evidence::Rejected);
}

#[test]
fn model_shift_does_not_turn_an_absolute_value_into_a_universal_threshold() {
    let lower = vec![
        -0.30, -0.28, -0.25, -0.22, -0.12, 0.01, 0.11, 0.18, 0.25, 0.27, 0.29, 0.30,
    ];
    let upper = lower.iter().map(|x| x + 0.55).collect::<Vec<_>>();
    let a = ReferenceScale::from_scores(lower);
    let b = ReferenceScale::from_scores(upper);
    let (Evidence::Supported(x), Evidence::Supported(y)) =
        (a.classify(Some(0.28)), b.classify(Some(0.28 + 0.55)))
    else {
        panic!("both should be supported against their own sample");
    };
    assert!((x - y).abs() < 1e-9);
    assert_eq!(a.classify(Some(f64::NAN)), Evidence::Missing);
}
