use super::{SourceId, SourceOperation};

pub(super) fn default_order(operation: SourceOperation) -> &'static [SourceId] {
    use SourceId::*;
    match operation {
        SourceOperation::Metadata => &[
            Monochrome,
            Musicbrainz,
            Deezer,
            Itunes,
            Netease,
            YandexMusic,
            Bandcamp,
            Khinsider,
            Youtube,
        ],
        SourceOperation::Artwork => &[
            CoverArtArchive,
            Monochrome,
            Deezer,
            Netease,
            Bandcamp,
            Khinsider,
        ],
        SourceOperation::Playback => &[HitmosFm, Netease, Youtube, Soundcloud, Bandcamp],
        SourceOperation::Download => &[Bandcamp, Netease, HitmosFm, Soundcloud, Youtube, VkMusic],
        SourceOperation::Lyrics => &[Lrclib, LrcRed],
    }
}

#[cfg(test)]
mod tests {
    use super::super::{definitions, resolve, SourceRule};
    use super::*;
    use SourceOperation::*;

    #[test]
    fn lrc_red_defaults_to_enabled_and_respects_a_saved_disablement() {
        let registry = definitions();
        let defaults = resolve(1, &[], &registry, |_, _| true);
        assert!(defaults.allows(Lyrics, SourceId::LrcRed));
        assert!(
            defaults.rule(Lyrics, SourceId::Lrclib).unwrap().priority
                < defaults.rule(Lyrics, SourceId::LrcRed).unwrap().priority
        );
        let disabled = SourceRule {
            operation: Lyrics,
            source: SourceId::LrcRed,
            enabled: false,
            priority: 1,
        };
        let saved = resolve(2, &[disabled], &registry, |_, _| true);
        assert_eq!(saved.rule(Lyrics, SourceId::LrcRed), Some(disabled));
        assert!(saved.allows(Lyrics, SourceId::Lrclib));
    }

    #[test]
    fn qq_music_cannot_be_enabled_by_an_unknown_policy_rule() {
        let rule = r#"{"operation":"lyrics","source":"qq_music","enabled":true,"priority":1}"#;
        assert!(serde_json::from_str::<SourceRule>(rule).is_err());
    }

    #[test]
    fn kugou_is_not_an_admissible_lyrics_source() {
        // Verified archive/API rights are required before adding this source.
        // A policy document cannot authorize an unregistered provider.
        let rule = r#"{"operation":"lyrics","source":"kugou","enabled":true,"priority":1}"#;
        assert!(serde_json::from_str::<SourceRule>(rule).is_err());
    }

    #[test]
    fn fresh_sections_use_the_default_order_without_overwriting_saved_priorities() {
        use SourceId::*;
        let registry = definitions();
        let fresh = resolve(1, &[], &registry, |_, _| true);
        let order = |operation| {
            let mut rules: Vec<_> = fresh
                .rules
                .iter()
                .filter(|r| r.operation == operation)
                .collect();
            rules.sort_by_key(|rule| rule.priority);
            rules.into_iter().map(|r| r.source).collect::<Vec<_>>()
        };
        assert_eq!(
            order(Metadata),
            vec![
                Monochrome,
                Musicbrainz,
                Deezer,
                Itunes,
                Netease,
                YandexMusic,
                Bandcamp,
                Khinsider,
                Youtube
            ]
        );
        assert_eq!(
            order(Artwork),
            vec![
                CoverArtArchive,
                Monochrome,
                Deezer,
                Netease,
                Bandcamp,
                Khinsider
            ]
        );
        assert_eq!(
            order(Playback),
            vec![HitmosFm, Netease, Youtube, Soundcloud, Bandcamp]
        );
        assert_eq!(
            order(Download),
            vec![Bandcamp, Netease, HitmosFm, Soundcloud, Youtube, VkMusic]
        );
        assert_eq!(order(Lyrics), vec![Lrclib, LrcRed]);
        let saved = [SourceRule {
            priority: 9,
            operation: Playback,
            source: Soundcloud,
            enabled: false,
        }];
        let custom = resolve(2, &saved, &registry, |_, _| true);
        assert_eq!(custom.rule(Playback, Soundcloud), Some(saved[0]));
        assert_eq!(custom.rule(Playback, HitmosFm).unwrap().priority, 100);
        assert_eq!(custom.rule(Download, Bandcamp).unwrap().priority, 0);
    }
}
