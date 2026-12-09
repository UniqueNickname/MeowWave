use std::{
    collections::HashMap,
    hash::Hash,
    net::IpAddr,
    time::{Duration, Instant},
};

const MAX_BUCKETS: usize = 4096;

/// Токен-ведро на ключ: не больше `limit` событий за окно `window`. Окно начинается
/// заново, как только старый интервал истёк; при исчерпании возвращается остаток окна
/// в секундах (для `Retry-After`). Ведра ограничены сверху, иначе словарь растёт
/// бесконечно под перебором ключей.
pub(crate) struct Limiter<K: Eq + Hash> {
    buckets: HashMap<K, Bucket>,
}

impl<K: Eq + Hash> Default for Limiter<K> {
    fn default() -> Self {
        Self {
            buckets: HashMap::new(),
        }
    }
}

impl<K: Eq + Hash> Limiter<K> {
    pub(crate) fn consume(&mut self, key: K, limit: u8, window: Duration) -> Result<(), u64> {
        let now = Instant::now();
        if self.buckets.len() >= MAX_BUCKETS && !self.buckets.contains_key(&key) {
            self.buckets
                .retain(|_, bucket| now.duration_since(bucket.started) < window);
            if self.buckets.len() >= MAX_BUCKETS {
                return Err(window.as_secs());
            }
        }
        let bucket = self.buckets.entry(key).or_insert(Bucket {
            started: now,
            attempts: 0,
        });
        let elapsed = now.duration_since(bucket.started);
        if elapsed >= window {
            *bucket = Bucket {
                started: now,
                attempts: 0,
            };
        } else if bucket.attempts >= limit {
            let remaining = window - elapsed;
            return Err(remaining.as_secs() + u64::from(remaining.subsec_nanos() != 0));
        }
        bucket.attempts += 1;
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct LoginAttempts {
    sources: Limiter<IpAddr>,
    accounts: Limiter<String>,
}

impl LoginAttempts {
    pub(crate) fn record(&mut self, source: IpAddr, username_key: &str) -> Result<(), u64> {
        self.sources.consume(source, 5, Duration::from_secs(60))?;
        self.accounts
            .consume(username_key.to_owned(), 10, Duration::from_secs(15 * 60))
    }
}

struct Bucket {
    started: Instant,
    attempts: u8,
}
