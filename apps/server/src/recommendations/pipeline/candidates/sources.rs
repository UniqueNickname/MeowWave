use std::collections::HashSet;

pub(super) fn balanced_sources(sources: [Vec<String>; 3], limit: usize) -> HashSet<String> {
    let mut sources = sources.map(Vec::into_iter);
    let mut result = HashSet::new();
    while result.len() < limit {
        let mut progressed = false;
        for source in &mut sources {
            for id in source.by_ref() {
                if result.insert(id) {
                    progressed = true;
                    break;
                }
            }
            if result.len() == limit {
                return result;
            }
        }
        if !progressed {
            break;
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balances_sources_without_spending_budget_on_duplicates() {
        let liked = (0..200).map(|id| format!("liked-{id}")).collect();
        let qualified = vec!["liked-0".into(), "played".into()];
        let saved = vec!["liked-0".into(), "album".into()];
        let result = balanced_sources([liked, qualified, saved], 5);
        assert_eq!(result.len(), 5);
        assert!(result.contains("played"));
        assert!(result.contains("album"));
        assert!(result.contains("liked-2"));
    }
}
