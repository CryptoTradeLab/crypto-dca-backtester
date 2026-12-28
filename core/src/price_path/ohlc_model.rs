//! # ohlc_model.rs — Fast-режим PricePathResolver
//!
//! Генерирует последовательность цен внутри свечи без тиковых данных.
//!
//! ## Два варианта порядка H/L
//!
//! На бычьей свече (close > open):
//!   - Вариант A: Open → Low → High → Close  (сначала откат, потом рост)
//!   - Вариант B: Open → High → Low → Close  (сначала рост, потом откат)
//!
//! ## Режимы выбора
//!
//! - `AlwaysLowFirst` — всегда Low перед High (консервативный, для Long)
//! - `AlwaysHighFirst` — всегда High перед Low (консервативный, для Short)
//! - `Deterministic(seed)` — псевдослучайный но воспроизводимый выбор
//!
//! ## Важность для Grid
//!
//! Если 3 SO стоят между Low и High одной свечи — порядок H/L определяет
//! сколько из них реально сработает в этом баре.

use crate::price_path::{PriceEvent, PriceEventKind, PricePathResolver};
use crate::types::Candle;

/// Режим Fast-модели
#[derive(Debug, Clone, Copy)]
pub enum PricePathMode {
    /// Всегда: Open → Low → High → Close
    /// Консервативный для Long (сначала достигаем Low — SO срабатывают)
    AlwaysLowFirst,

    /// Всегда: Open → High → Low → Close
    /// Консервативный для Short
    AlwaysHighFirst,

    /// Детерминированный псевдослучайный выбор по хешу timestamp
    /// Воспроизводим: одни данные → одинаковый результат
    Deterministic,
}

pub struct OhlcPriceModel {
    mode: PricePathMode,
}

impl OhlcPriceModel {
    pub fn new(mode: PricePathMode) -> Self {
        OhlcPriceModel { mode }
    }

    /// Определить порядок High/Low для данной свечи
    fn high_before_low(&self, candle: &Candle) -> bool {
        match self.mode {
            PricePathMode::AlwaysLowFirst  => false,
            PricePathMode::AlwaysHighFirst => true,
            PricePathMode::Deterministic   => {
                // Хеш timestamp — детерминирован, равномерно 50/50
                // XOR-shift простой и быстрый
                let mut x = candle.open_time as u64;
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x % 2 == 0
            }
        }
    }

    /// Интерполировать timestamp для промежуточной точки
    /// Делим минутную свечу на 4 равных отрезка
    fn ts(&self, candle: &Candle, quarter: u8) -> i64 {
        candle.open_time + (quarter as i64) * 15_000 // 15 секунд
    }
}

impl PricePathResolver for OhlcPriceModel {
    /// Разложить свечу в 4 ценовых события: Open, (High|Low), (Low|High), Close
    fn resolve(&self, candle: &Candle) -> Vec<PriceEvent> {
        let high_first = self.high_before_low(candle);

        let (second_kind, second_price, third_kind, third_price) = if high_first {
            (PriceEventKind::High, candle.high, PriceEventKind::Low, candle.low)
        } else {
            (PriceEventKind::Low, candle.low, PriceEventKind::High, candle.high)
        };

        vec![
            PriceEvent {
                timestamp: self.ts(candle, 0),
                price: candle.open,
                kind: PriceEventKind::Open,
            },
            PriceEvent {
                timestamp: self.ts(candle, 1),
                price: second_price,
                kind: second_kind,
            },
            PriceEvent {
                timestamp: self.ts(candle, 2),
                price: third_price,
                kind: third_kind,
            },
            PriceEvent {
                timestamp: self.ts(candle, 3),
                price: candle.close,
                kind: PriceEventKind::Close,
            },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_candle(open: f64, high: f64, low: f64, close: f64) -> Candle {
        Candle {
            symbol: "BTCUSDT".into(),
            open_time: 1_700_000_000_000,
            open, high, low, close,
            volume: 1.0,
        }
    }

    #[test]
    fn test_low_first_mode() {
        let model = OhlcPriceModel::new(PricePathMode::AlwaysLowFirst);
        let candle = make_candle(50_000.0, 51_000.0, 49_000.0, 50_500.0);
        let events = model.resolve(&candle);

        assert_eq!(events.len(), 4);
        assert_eq!(events[0].kind, PriceEventKind::Open);
        assert_eq!(events[1].kind, PriceEventKind::Low);
        assert_eq!(events[2].kind, PriceEventKind::High);
        assert_eq!(events[3].kind, PriceEventKind::Close);

        assert!((events[1].price - 49_000.0).abs() < 0.01);
        assert!((events[2].price - 51_000.0).abs() < 0.01);
    }

    #[test]
    fn test_high_first_mode() {
        let model = OhlcPriceModel::new(PricePathMode::AlwaysHighFirst);
        let candle = make_candle(50_000.0, 51_000.0, 49_000.0, 50_500.0);
        let events = model.resolve(&candle);

        assert_eq!(events[1].kind, PriceEventKind::High);
        assert_eq!(events[2].kind, PriceEventKind::Low);
    }

    #[test]
    fn test_deterministic_is_reproducible() {
        let model = OhlcPriceModel::new(PricePathMode::Deterministic);
        let candle = make_candle(50_000.0, 51_000.0, 49_000.0, 50_500.0);

        // Одна и та же свеча → одинаковый результат всегда
        let e1 = model.resolve(&candle);
        let e2 = model.resolve(&candle);
        assert_eq!(e1[1].kind, e2[1].kind);
    }

    #[test]
    fn test_timestamps_ascending() {
        let model = OhlcPriceModel::new(PricePathMode::AlwaysLowFirst);
        let candle = make_candle(50_000.0, 51_000.0, 49_000.0, 50_500.0);
        let events = model.resolve(&candle);

        for w in events.windows(2) {
            assert!(w[1].timestamp > w[0].timestamp);
        }
    }
}
