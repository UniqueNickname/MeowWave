// Конфигурация сервера (docs/SERVER.md, строка 7): единственный источник
// размещенческих параметров. Лимиты воркера анализа эмбеддингов — CPU-время,
// память, одновременные анализы и частота постановки задаются конфигурацией,
// а не хардкодом в бинаре (ADR-20, SERVER.md).

use std::{env, num::ParseIntError};

pub struct ServerConfig {
    pub embedding_cpu_time_ms: u64,
    pub embedding_memory_bytes: u64,
    pub embedding_concurrent_analyses: u64,
    pub embedding_enqueue_rate_per_minute: u64,
}

impl ServerConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        Ok(Self {
            embedding_cpu_time_ms: parse_env("MEOWWAVE_EMBEDDING_CPU_TIME_MS", 2000)?,
            embedding_memory_bytes: parse_env("MEOWWAVE_EMBEDDING_MEMORY_BYTES", 64 * 1024 * 1024)?,
            embedding_concurrent_analyses: parse_env("MEOWWAVE_EMBEDDING_CONCURRENT_ANALYSES", 20)?,
            embedding_enqueue_rate_per_minute: parse_env(
                "MEOWWAVE_EMBEDDING_ENQUEUE_RATE_PER_MINUTE",
                10,
            )?,
        })
    }
}

#[derive(thiserror::Error, Debug)]
pub enum ConfigError {
    #[error("configuration variable {0} is missing")]
    Missing(String),
    #[error("configuration variable {0} is invalid: {1}")]
    Invalid(String, ParseIntError),
}

fn parse_env(name: &str, default: u64) -> Result<u64, ConfigError> {
    match env::var(name) {
        Ok(value) => value
            .parse::<u64>()
            .map_err(|error| ConfigError::Invalid(name.to_owned(), error)),
        Err(env::VarError::NotPresent) => Ok(default),
        Err(_) => Err(ConfigError::Missing(name.to_owned())),
    }
}
