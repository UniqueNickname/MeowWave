// Тrait AudioAnalyzer (docs/EMBEDDINGS.md): вход — снимок аудио,
// выход — float32-вектор с L2-нормализацией. Реальная модель ещё не выбрана
// (T-05…T-07 закрыты только частично), поэтому абстракция расширяемая:
// тестовая реализация — детерминированный синтетический вектор из байтов аудио.

pub trait AudioAnalyzer: Send + Sync {
    /// Анализ снимка аудио: вычисляет float32-вектор с L2-нормализацией.
    /// Выход — little-endian float32, длина = dim * 4 байт.
    fn analyze(&self, audio: &[u8], dim: usize) -> Result<Vec<u8>, AnalysisError>;
}

#[derive(thiserror::Error, Debug)]
pub enum AnalysisError {
    #[error("audio snapshot is empty")]
    EmptyAudio,
    #[error("audio snapshot exceeds memory limit")]
    MemoryExceeded,
    #[error("vector normalization failed: zero norm")]
    ZeroNorm,
    #[error("vector contains non-finite values")]
    NonFinite,
}

// Детерминированный синтетический вектор: вычисляет float32 из байтов аудио
// через суммирование байт с последующей L2-нормализацией. Тестовая реализация
// для абстракции AudioAnalyzer — реальная модель ещё не выбрана.
pub struct SyntheticAnalyzer;

impl AudioAnalyzer for SyntheticAnalyzer {
    fn analyze(&self, audio: &[u8], dim: usize) -> Result<Vec<u8>, AnalysisError> {
        if audio.is_empty() || dim == 0 {
            return Err(AnalysisError::EmptyAudio);
        }

        // Вычислицаем float32-вектор из байтов аудио: суммируем байты
        // в f32, затем L2-нормализация.
        let mut vector = vec![0f32; dim];
        for (i, &byte) in audio.iter().enumerate() {
            let idx = i % dim;
            vector[idx] += byte as f32 / 255.0;
        }

        // L2-нормализация: вычислицаем norm, проверяем на ноль/NaN/Inf,
        // нормализуем vector.
        let norm = vector.iter().map(|v| v * v).sum::<f32>().sqrt();
        if norm.is_nan() || norm.is_infinite() || norm == 0.0 {
            return Err(if norm == 0.0 {
                AnalysisError::ZeroNorm
            } else {
                AnalysisError::NonFinite
            });
        }

        for v in &mut vector {
            *v /= norm;
        }

        // Выход: little-endian float32, длина = dim * 4 байт.
        let bytes = vector
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<u8>>();
        Ok(bytes)
    }
}

// Проверка лимита памяти: снимок аудио не превышает лимит из конфигурации.
pub fn check_memory_limit(audio: &[u8], limit: u64) -> Result<(), AnalysisError> {
    if audio.len() as u64 > limit {
        return Err(AnalysisError::MemoryExceeded);
    }
    Ok(())
}
