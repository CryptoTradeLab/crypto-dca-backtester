//! # margin_tiers.rs — тиры Maintenance Margin Bybit USDT-perp
//!
//! Формула Bybit: `MM = Position Value × MMR − MM Deduction`
//! MMR и deduction зависят от номинала позиции (risk limit tier).

/// Один тир risk limit Bybit
#[derive(Debug, Clone, Copy)]
pub struct MarginTier {
    /// Верхняя граница номинала позиции (USDT), включительно
    pub max_notional: f64,
    /// Maintenance Margin Rate (доля, 0.005 = 0.5%)
    pub mmr: f64,
    /// MM Deduction (USDT) для непрерывности между тирами
    pub mm_deduction: f64,
}

/// Таблица тиров для одной пары
#[derive(Debug, Clone)]
pub struct MarginTierTable {
    tiers: Vec<MarginTier>,
}

impl MarginTierTable {
    /// Таблица по умолчанию для BTC/ETH (tier-1 MMR 0.5%).
    pub fn btc_usdt() -> Self {
        Self::from_tiers(vec![
            MarginTier {
                max_notional: 2_000_000.0,
                mmr: 0.005,
                mm_deduction: 0.0,
            },
            MarginTier {
                max_notional: 4_000_000.0,
                mmr: 0.0055,
                mm_deduction: 1_000.0,
            },
            MarginTier {
                max_notional: f64::INFINITY,
                mmr: 0.006,
                mm_deduction: 3_000.0,
            },
        ])
    }

    /// Типичные тиры альткоинов (LABUSDT, HYPEUSDT и др.)
    pub fn altcoin_usdt() -> Self {
        Self::from_tiers(vec![
            MarginTier {
                max_notional: 50_000.0,
                mmr: 0.005,
                mm_deduction: 0.0,
            },
            MarginTier {
                max_notional: 250_000.0,
                mmr: 0.0065,
                mm_deduction: 75.0,
            },
            MarginTier {
                max_notional: 1_000_000.0,
                mmr: 0.01,
                mm_deduction: 950.0,
            },
            MarginTier {
                max_notional: f64::INFINITY,
                mmr: 0.015,
                mm_deduction: 5_950.0,
            },
        ])
    }

    /// Выбрать таблицу по символу (MVP: BTC/ETH vs alt).
    pub fn for_symbol(symbol: &str) -> Self {
        let s = symbol.to_uppercase();
        if s.starts_with("BTC") || s.starts_with("ETH") {
            Self::btc_usdt()
        } else {
            Self::altcoin_usdt()
        }
    }

    /// Построить таблицу из отсортированных тиров.
    pub fn from_tiers(mut tiers: Vec<MarginTier>) -> Self {
        tiers.sort_by(|a, b| {
            a.max_notional
                .partial_cmp(&b.max_notional)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        MarginTierTable { tiers }
    }

    /// MMR для номинала позиции (mark × size).
    pub fn mmr_at(&self, position_value: f64) -> f64 {
        self.tier_for(position_value).mmr
    }

    /// Maintenance Margin по правилам Bybit.
    pub fn maintenance_margin(&self, position_value: f64) -> f64 {
        if position_value <= 0.0 {
            return 0.0;
        }
        let tier = self.tier_for(position_value);
        (position_value * tier.mmr - tier.mm_deduction).max(0.0)
    }

    fn tier_for(&self, position_value: f64) -> MarginTier {
        for tier in &self.tiers {
            if position_value <= tier.max_notional {
                return *tier;
            }
        }
        *self.tiers.last().unwrap_or(&MarginTier {
            max_notional: f64::INFINITY,
            mmr: 0.005,
            mm_deduction: 0.0,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tier1_altcoin_mm() {
        let table = MarginTierTable::altcoin_usdt();
        let mm = table.maintenance_margin(10_000.0);
        assert!((mm - 50.0).abs() < 0.01);
    }

    #[test]
    fn test_tier2_deduction_applied() {
        let table = MarginTierTable::altcoin_usdt();
        let mm = table.maintenance_margin(100_000.0);
        // 100_000 × 0.0065 − 75 = 575
        assert!((mm - 575.0).abs() < 0.01);
    }
}
