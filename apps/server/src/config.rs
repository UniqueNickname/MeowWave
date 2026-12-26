//! Fixed application limits. Deployment-specific paths and ports remain configurable.

pub struct ServerConfig {
    pub embedding_cpu_time_ms: u64,
    pub embedding_memory_bytes: u64,
    pub embedding_concurrent_analyses: u64,
    pub embedding_enqueue_rate_per_minute: u64,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            embedding_cpu_time_ms: 2000,
            embedding_memory_bytes: 67_108_864,
            embedding_concurrent_analyses: 20,
            embedding_enqueue_rate_per_minute: 10,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn application_embedding_limits_are_fixed() {
        let config = ServerConfig::default();
        assert_eq!(config.embedding_cpu_time_ms, 2000);
        assert_eq!(config.embedding_memory_bytes, 67_108_864);
        assert_eq!(config.embedding_concurrent_analyses, 20);
        assert_eq!(config.embedding_enqueue_rate_per_minute, 10);
    }
}
