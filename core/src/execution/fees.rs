//! # fees.rs — комиссионная модель
//!
//! Ставка задаётся через `BacktestConfig.commission_pct` (например 0.1 = 0.1%).
//! Комиссия в USDT = цена × количество × ставка.

/// Конфигурация комиссии для одного прогона бэктеста
#[derive(Debug, Clone, Copy)]
pub struct BybitFees {
    /// Ставка как доля (0.001 = 0.1%)
    rate: f64,
}

impl BybitFees {
    /// Ставка Bybit taker по умолчанию (0.055%)
    pub const DEFAULT_TAKER_RATE: f64 = 0.00055;

    /// Ставка Bybit maker по умолчанию (0.020%)
    pub const DEFAULT_MAKER_RATE: f64 = 0.00020;

    /// Создать из процента комиссии (например 0.1 = 0.1%)
    pub fn from_commission_pct(commission_pct: f64) -> Self {
        BybitFees {
            rate: commission_pct / 100.0,
        }
    }

    /// Рассчитать комиссию за сделку
    ///
    /// # Аргументы
    /// * `fill_price` — цена исполнения
    /// * `quantity` — количество в базовой валюте (BTC)
    pub fn calculate(&self, fill_price: f64, quantity: f64) -> f64 {
        fill_price * quantity * self.rate
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_taker_fee() {
        // 0.1 BTC по 50000 USDT, 0.055%
        let fees = BybitFees::from_commission_pct(0.055);
        let fee = fees.calculate(50_000.0, 0.1);
        assert!((fee - 2.75).abs() < 0.001);
    }

    #[test]
    fn test_maker_fee() {
        // 0.1 BTC по 50000 USDT, 0.02%
        let fees = BybitFees::from_commission_pct(0.02);
        let fee = fees.calculate(50_000.0, 0.1);
        assert!((fee - 1.0).abs() < 0.001);
    }
}
