//! # candle_cache.rs — кэш агрегированных свечей для UI
//!
//! При смене таймфрейма фронтенд запрашивает тот же символ с другим
//! `interval_ms`. Агрегация M1 → бары идёт в ядре (Rust).
//!
//! Ключ кэша включает символ, длину бара И диапазон [from, to], потому что
//! get_candles теперь грузит только окно графика (см. вариант А): загруженный
//! стор уже ограничен диапазоном, и агрегация считается именно по нему.
//! Чтобы зум/сдвиг окна не «отравляли» кэш узким диапазоном, диапазон в ключе.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::types::Candle;

/// Кэш агрегированных баров, готовых к отдаче в UI.
pub struct CandleCache {
    inner: Mutex<HashMap<String, Vec<Candle>>>,
}

impl Default for CandleCache {
    fn default() -> Self {
        Self::new()
    }
}

impl CandleCache {
    pub fn new() -> Self {
        CandleCache {
            inner: Mutex::new(HashMap::new()),
        }
    }

    /// Ключ кэша: символ + длина бара + диапазон (мс).
    pub fn key(symbol: &str, interval_ms: i64, from_ts: i64, to_ts: i64) -> String {
        format!("{}|{}|{}|{}", symbol, interval_ms, from_ts, to_ts)
    }

    /// Взять готовые бары из кэша, если есть.
    pub fn get(&self, key: &str) -> Option<Vec<Candle>> {
        self.inner.lock().ok().and_then(|m| m.get(key).cloned())
    }

    /// Сохранить готовые бары в кэш.
    pub fn insert(&self, key: String, candles: Vec<Candle>) {
        if let Ok(mut m) = self.inner.lock() {
            // Ограничение роста: при переполнении очищаем старые записи.
            if m.len() > 200 {
                m.clear();
            }
            m.insert(key, candles);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut m) = self.inner.lock() {
            m.clear();
        }
    }
}
