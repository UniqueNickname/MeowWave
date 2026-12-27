//! One bounded pass over fixed HTTPS origins. Never derive a host from search input.
#[cfg(test)]
use super::HITMOS_MIRRORS;
use super::{parse, Candidate, MusicError, MusicProvider, Url};
use std::future::Future;

pub(super) enum Lookup<'a> {
    Search(&'a str),
    Song(&'a str),
    ExactSearch(&'a str, &'a str),
}

impl Lookup<'_> {
    pub(super) fn url(&self, host: &str) -> Result<Url, MusicError> {
        let mut url =
            Url::parse(&format!("https://{host}/")).map_err(|_| MusicError::ProviderFailed)?;
        match self {
            Self::Song(id) => url.set_path(&format!("/song/{id}")),
            Self::Search(query) | Self::ExactSearch(query, _) => {
                url.set_path("/search");
                url.query_pairs_mut().append_pair("q", query);
            }
        }
        Ok(url)
    }
}

pub(super) async fn lookup<F>(
    provider: MusicProvider,
    lookup: Lookup<'_>,
    mut fetch: impl FnMut(Url) -> F,
) -> Result<Vec<Candidate>, MusicError>
where
    F: Future<Output = Result<String, MusicError>>,
{
    if provider != MusicProvider::HitmosFm {
        return Err(MusicError::ProviderUnavailable);
    }
    let mut last = Err(MusicError::ProviderFailed);
    for host in crate::hitmos_policy::ordered() {
        let url = lookup.url(host)?;
        crate::search_trace::event("hitmo_mirror_started", || serde_json::json!({"host": host}));
        let result = fetch(url)
            .await
            .and_then(|html| parse::candidates(provider, &html));
        match result {
            Ok(mut rows) => {
                if let Lookup::Song(id) | Lookup::ExactSearch(_, id) = lookup {
                    rows.retain(|row| row.track.external_id == id);
                }
                crate::search_trace::event("hitmo_mirror_finished", || {
                    serde_json::json!({
                        "host": host, "usable": rows.len(),
                    })
                });
                if !rows.is_empty() {
                    return Ok(rows);
                }
                last = Ok(rows);
            }
            Err(error) => {
                crate::search_trace::event("hitmo_mirror_finished", || {
                    serde_json::json!({
                        "host": host, "error": error,
                    })
                });
                if error == MusicError::DiscoveryBusy {
                    return Err(error);
                }
                if last.is_err() {
                    last = Err(error);
                }
            }
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::ready;

    fn record(id: u64) -> String {
        let row = serde_json::json!({
            "title": "Sneaky Snitch", "artist": "Kevin Macleod", "duration": 136, "id": id,
            "download": "https://dw1.hitmos.fm/sample.mp3",
        });
        format!(
            "self.__next_f.push({})",
            serde_json::json!([1, row.to_string()])
        )
    }

    #[tokio::test]
    async fn retries_error_and_empty_then_stops_at_the_first_usable_page() {
        let mut hosts = Vec::new();
        let rows = lookup(
            MusicProvider::HitmosFm,
            Lookup::Search("Kevin MacLeod Sneaky Snitch"),
            |url| {
                assert!(super::super::page_host(&url));
                assert_eq!(url.path(), "/search");
                hosts.push(url.host_str().unwrap().to_owned());
                ready(match hosts.len() {
                    1 => Err(MusicError::ProviderTimeout),
                    2 => Ok(String::new()),
                    _ => Ok(record(10438673)),
                })
            },
        )
        .await
        .unwrap();
        assert_eq!(hosts, ["hitmos.fm", "hitmos.pro", "hitmo.net"]);
        assert_eq!(rows[0].track.external_id, "10438673");
        assert_eq!(rows[0].track.duration_ms, Some(136000));
    }

    #[tokio::test]
    async fn descriptor_fallback_never_substitutes_another_song() {
        let mut count = 0;
        let rows = lookup(MusicProvider::HitmosFm, Lookup::Song("2"), |url| {
            assert_eq!(url.path(), "/song/2");
            count += 1;
            ready(Ok(record(count)))
        })
        .await
        .unwrap();
        assert_eq!(count, 2);
        assert_eq!(rows[0].track.external_id, "2");
    }

    #[tokio::test]
    async fn rate_limit_stops_mirror_fallback() {
        let mut paths = Vec::new();
        let result = lookup(MusicProvider::HitmosFm, Lookup::Search("fixture"), |url| {
            paths.push(url.host_str().unwrap().to_owned());
            ready(Err(MusicError::DiscoveryBusy))
        })
        .await;
        assert!(matches!(result, Err(MusicError::DiscoveryBusy)));
        assert_eq!(paths, ["hitmos.fm"]);
    }

    #[tokio::test]
    async fn storage_descriptor_miss_never_searches_by_title() {
        let mut paths = Vec::new();
        let result = super::super::resolve_uncached(MusicProvider::HitmosFm, "42", "", |url| {
            paths.push(url.path().to_owned());
            ready(Ok(record(43)))
        })
        .await;
        assert_eq!(result, Err(MusicError::ProviderUnavailable));
        assert_eq!(paths, ["/song/42"; HITMOS_MIRRORS.len()]);
    }

    #[tokio::test]
    async fn a_rate_limited_descriptor_cannot_fall_back_to_title_search() {
        let mut paths = Vec::new();
        let result =
            super::super::resolve_uncached(MusicProvider::HitmosFm, "42", "Sneaky Snitch", |url| {
                paths.push(url.path().to_owned());
                ready(Err(MusicError::DiscoveryBusy))
            })
            .await;
        assert_eq!(result, Err(MusicError::DiscoveryBusy));
        assert_eq!(paths, ["/song/42"]);
    }

    #[test]
    fn redirects_are_limited_to_known_https_hosts() {
        for raw in [
            "http://hitmo.net/",
            "http://music.hitmo.net/",
            "https://ru.hitmoxx.com.evil.test/",
            "https://hitmo.net.evil.org/",
            "https://hitmos.pro:1234/",
            "https://u@hitmos.fm/",
        ] {
            assert!(!super::super::page_host(&Url::parse(raw).unwrap()));
        }
        for host in ["rus.hitmos.fm", "ru.hitmoxx.com", "music.hitmo.net"] {
            let url = Url::parse(&format!("https://{host}/search?q=test")).unwrap();
            assert!(super::super::page_host(&url));
            assert!(!super::super::media_host(&url));
        }
    }
}
