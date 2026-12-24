//! Opt-in transition to serving only already available, verified Storage audio.
//! The policy does not alter databases, file layout or provider configuration.

pub(crate) fn ready_only() -> bool {
    enabled(std::env::var("MEOWWAVE_STORAGE_ONLY").ok().as_deref())
}

fn enabled(value: Option<&str>) -> bool {
    value == Some("true")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_only_cutover_is_explicit_and_backward_compatible() {
        assert!(enabled(Some("true")));
        for value in [None, Some("false"), Some(""), Some("1"), Some("TRUE")] {
            assert!(!enabled(value));
        }
    }
}
