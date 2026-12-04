use std::{
    collections::HashMap,
    hash::Hash,
    net::IpAddr,
    time::{Duration, Instant},
};

const MAX_BUCKETS: usize = 4096;

#[derive(Default)]
pub(super) struct LoginAttempts {
    sources: HashMap<IpAddr, Bucket>,
    accounts: HashMap<String, Bucket>,
}

impl LoginAttempts {
    pub(super) fn record(&mut self, source: IpAddr, username_key: &str) -> Result<(), u64> {
        let now = Instant::now();
        consume(&mut self.sources, source, now, 5, Duration::from_secs(60))?;
        consume(
            &mut self.accounts,
            username_key.to_owned(),
            now,
            10,
            Duration::from_secs(15 * 60),
        )
    }
}

struct Bucket {
    started: Instant,
    attempts: u8,
}

fn consume<K: Eq + Hash>(
    buckets: &mut HashMap<K, Bucket>,
    key: K,
    now: Instant,
    limit: u8,
    window: Duration,
) -> Result<(), u64> {
    if buckets.len() >= MAX_BUCKETS && !buckets.contains_key(&key) {
        buckets.retain(|_, bucket| now.duration_since(bucket.started) < window);
        if buckets.len() >= MAX_BUCKETS {
            return Err(window.as_secs());
        }
    }
    let bucket = buckets.entry(key).or_insert(Bucket {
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
