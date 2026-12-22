use super::*;

#[test]
fn alternatives_never_replace_the_original_or_rewrite_mixed_queries() {
    let ru = QueryPlan::new("Тшкмфтф").unwrap();
    assert_eq!(ru.normalized, "тшкмфтф");
    assert!(ru.variants.contains(&"nirvana".into()));
    assert!(QueryPlan::new("ghbdtn")
        .unwrap()
        .variants
        .contains(&"привет".into()));
    let mixed = QueryPlan::new("Ado 踊").unwrap();
    assert_eq!(mixed.normalized, "ado 踊");
    assert!(mixed.variants.is_empty());
    assert!(QueryPlan::new("x\nalpha").is_none());
}

#[test]
fn exact_prefix_alias_and_typo_have_separate_ranks() {
    assert_eq!(match_quality("nirvana", "Nirvana"), Match::Exact);
    assert_eq!(match_quality("nir", "Nirvana"), Match::Prefix);
    assert_eq!(match_quality("San-Z", "Sān-Z"), Match::Normalized);
    assert_eq!(match_quality("HOYO MiX", "HOYO-MiX"), Match::Exact);
    assert_eq!(match_quality("linkn park", "Linkin Park"), Match::Near(1));
    assert_eq!(match_quality("Nirvna", "Nirvana"), Match::Near(1));
    assert_eq!(match_quality("Nivрана", "Nirvana"), Match::NoMatch);
    assert_eq!(match_quality("Niravna", "Nirvana"), Match::Near(1));
    assert_eq!(match_quality("ABC", "ABD"), Match::NoMatch);
    assert_eq!(match_quality("Fixture", "Fixture (Live)"), Match::Prefix);
}

#[test]
fn japanese_marks_and_limits_are_preserved() {
    assert_eq!(match_quality("初音", "初音ミク"), Match::Prefix);
    assert_ne!(match_quality("か", "が"), Match::Exact);
    assert!(QueryPlan::new("初音").unwrap().probes.is_empty());
    assert!(QueryPlan::new(&"a".repeat(201)).is_none());
    assert!(QueryPlan::new("a b c d e f g h i j k l m n o p q r s t u v w x y").is_none());
    assert!(
        QueryPlan::new("Longword with all sorts of interesting punctuation")
            .unwrap()
            .probes
            .len()
            <= MAX_PROBES
    );
}
