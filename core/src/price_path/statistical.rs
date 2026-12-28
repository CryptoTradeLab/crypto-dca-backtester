//! # statistical.rs — Normal-режим PricePathResolver
//!
//! Статистическая модель пути цены внутри свечи.
//! На основе калибровки тиковых данных: цена в ~85–89% случаев
//! идёт против итогового направления свечи, затем разворачивается.

use crate::price_path::{PriceEvent, PriceEventKind, PricePathResolver};
use crate::types::Candle;

/// Статистическая модель пути цены.
/// `bull_low_first_pct` — доля случаев (0..100), когда на бычьей свече Low раньше High.
/// На медвежьей — зеркально (High раньше Low с той же долей).
pub struct StatisticalModel {
    pub bull_low_first_pct: f64,
}

impl StatisticalModel {
    /// Создать модель с заданным процентом Low-first на бычьих свечах.
    pub fn new(bull_low_first_pct: f64) -> Self {
        StatisticalModel { bull_low_first_pct }
    }
}

impl PricePathResolver for StatisticalModel {
    /// Разложить свечу в 4 ценовых события с учётом статистического порядка H/L.
    fn resolve(&self, candle: &Candle) -> Vec<PriceEvent> {
        let bullish = candle.close >= candle.open;
        // Хеш timestamp — детерминированный псевдослучайный выбор (как Deterministic)
        let mut x = candle.open_time as u64;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        let rand_pct = (x % 100) as f64; // 0.0 .. 99.99

        // Бычья: Low-first с долей P%. Медвежья: High-first с долей P%.
        let low_first = if bullish {
            rand_pct < self.bull_low_first_pct
        } else {
            rand_pct >= self.bull_low_first_pct
        };

        let quarter_ms = 15_000i64; // 60с / 4
        let ts = |q: u8| candle.open_time + (q as i64) * quarter_ms;

        let (second_kind, second_price, third_kind, third_price) = if low_first {
            (PriceEventKind::Low, candle.low, PriceEventKind::High, candle.high)
        } else {
            (PriceEventKind::High, candle.high, PriceEventKind::Low, candle.low)
        };

        vec![
            PriceEvent { timestamp: ts(0), price: candle.open, kind: PriceEventKind::Open },
            PriceEvent { timestamp: ts(1), price: second_price, kind: second_kind },
            PriceEvent { timestamp: ts(2), price: third_price, kind: third_kind },
            PriceEvent { timestamp: ts(3), price: candle.close, kind: PriceEventKind::Close },
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash_pct(open_time: i64) -> f64 {
        let mut x = open_time as u64;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % 100) as f64
    }

    fn make_candle(open_time: i64, open: f64, high: f64, low: f64, close: f64) -> Candle {
        Candle {
            symbol: "BTCUSDT".into(),
            open_time,
            open,
            high,
            low,
            close,
            volume: 1.0,
        }
    }

    fn find_open_time(target_below: bool, threshold: f64) -> i64 {
        for t in 1_700_000_000_000i64..1_700_000_010_000 {
            let pct = hash_pct(t);
            let below = pct < threshold;
            if below == target_below {
                return t;
            }
        }
        panic!("no suitable open_time found");
    }

    #[test]
    fn test_bullish_low_first_when_rand_below_threshold() {
        let pct = 85.0;
        let open_time = find_open_time(true, pct);
        assert!(hash_pct(open_time) < pct);

        let model = StatisticalModel::new(pct);
        let candle = make_candle(open_time, 50_000.0, 51_000.0, 49_000.0, 50_500.0);
        let events = model.resolve(&candle);

        assert_eq!(events[1].kind, PriceEventKind::Low);
        assert_eq!(events[2].kind, PriceEventKind::High);
    }

    #[test]
    fn test_bearish_high_first_when_rand_below_threshold() {
        let pct = 85.0;
        let open_time = find_open_time(true, pct);
        assert!(hash_pct(open_time) < pct);

        let model = StatisticalModel::new(pct);
        let candle = make_candle(open_time, 50_500.0, 51_000.0, 49_000.0, 50_000.0);
        let events = model.resolve(&candle);

        assert_eq!(events[1].kind, PriceEventKind::High);
        assert_eq!(events[2].kind, PriceEventKind::Low);
    }

    #[test]
    fn test_deterministic_reproducible() {
        let model = StatisticalModel::new(85.0);
        let candle = make_candle(1_700_000_000_000, 50_000.0, 51_000.0, 49_000.0, 50_500.0);

        let e1 = model.resolve(&candle);
        let e2 = model.resolve(&candle);
        assert_eq!(e1[1].kind, e2[1].kind);
        assert_eq!(e1[2].kind, e2[2].kind);
    }

    #[test]
    fn test_threshold_zero_gives_always_high_first_on_bullish() {
        let model = StatisticalModel::new(0.0);
        let candle = make_candle(1_700_000_000_000, 50_000.0, 51_000.0, 49_000.0, 50_500.0);
        let events = model.resolve(&candle);

        assert_eq!(events[1].kind, PriceEventKind::High);
        assert_eq!(events[2].kind, PriceEventKind::Low);
    }
}
