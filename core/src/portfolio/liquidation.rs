//! # liquidation.rs — движок ликвидаций UTA Cross (Bybit)
//!
//! Триггеры:
//! 1. **Account MMR ≥ 100%** — Margin Balance ≤ Total Maintenance Margin
//! 2. **Cross LP** — mark пересёк решённую цену (Full-режим; в Fast только п.1)

use crate::portfolio::margin_tiers::MarginTierTable;
use crate::portfolio::uta_margin::uta_snapshot;
use crate::types::{Account, Position, Side};

/// Режим проверки ликвидации (hot path vs полный).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LiquidationCheckMode {
    /// Только `margin_balance ≤ total_mm`, без LP и бинарного поиска.
    Fast,
    #[default]
    Full,
}

/// Результат проверки ликвидации
#[derive(Debug, Clone, Copy)]
pub struct LiquidationCheck {
    pub should_liquidate: bool,
    pub account_mmr: f64,
    /// Индикативная cross LP (лениво — только при Full + ликвидация)
    pub liquidation_price: Option<f64>,
}

/// Быстрая проверка: Account MMR ≥ 100% (без расчёта LP).
pub fn is_account_liquidated_fast(
    account: &Account,
    focus_symbol: &str,
    mark: f64,
    tiers: &MarginTierTable,
) -> bool {
    if account.positions.values().all(|p| p.is_empty()) {
        return false;
    }
    let snap = uta_snapshot(account, focus_symbol, mark, tiers);
    snap.total_maintenance_margin > 0.0 && snap.margin_balance <= snap.total_maintenance_margin
}

/// Проверить ликвидацию UTA при цене маркировки фокус-символа.
pub fn check_liquidation(
    account: &Account,
    focus_symbol: &str,
    mark: f64,
    tiers: &MarginTierTable,
    mode: LiquidationCheckMode,
) -> LiquidationCheck {
    if account.positions.values().all(|p| p.is_empty()) {
        return LiquidationCheck {
            should_liquidate: false,
            account_mmr: 0.0,
            liquidation_price: None,
        };
    }

    let snap = uta_snapshot(account, focus_symbol, mark, tiers);

    if snap.total_maintenance_margin > 0.0 && snap.margin_balance <= snap.total_maintenance_margin {
        let lp = if mode == LiquidationCheckMode::Full {
            cross_liquidation_price(account, focus_symbol, mark, tiers)
        } else {
            None
        };
        return LiquidationCheck {
            should_liquidate: true,
            account_mmr: snap.account_mmr,
            liquidation_price: lp.or(Some(mark)),
        };
    }

    if mode == LiquidationCheckMode::Full {
        if let Some(pos) = account.positions.get(focus_symbol) {
            if !pos.is_empty() {
                if let Some(lp) = cross_liquidation_price(account, focus_symbol, mark, tiers) {
                    let hit = match pos.side {
                        Side::Buy => mark <= lp,
                        Side::Sell => mark >= lp,
                    };
                    if hit {
                        return LiquidationCheck {
                            should_liquidate: true,
                            account_mmr: snap.account_mmr,
                            liquidation_price: Some(lp),
                        };
                    }
                }
            }
        }
    }

    LiquidationCheck {
        should_liquidate: false,
        account_mmr: snap.account_mmr,
        liquidation_price: None,
    }
}

/// Cross liquidation price: закрытая формула tier-1 или бинарный поиск.
pub fn cross_liquidation_price(
    account: &Account,
    symbol: &str,
    _mark: f64,
    tiers: &MarginTierTable,
) -> Option<f64> {
    let pos = account.positions.get(symbol)?;
    if pos.is_empty() || pos.size < 1e-12 {
        return None;
    }

    if let Some(lp) = solve_lp_closed_form(account, pos, tiers) {
        return Some(lp);
    }

    solve_lp_binary_search(account, pos, tiers)
}

/// Tier-1 без deduction: `margin_balance(P) = size × P × mmr`.
fn solve_lp_closed_form(
    account: &Account,
    pos: &Position,
    tiers: &MarginTierTable,
) -> Option<f64> {
    let entry_value = pos.size * pos.avg_entry_price;
    let mmr = tiers.mmr_at(entry_value);
    if (tiers.maintenance_margin(entry_value) - entry_value * mmr).abs() > 1e-6 {
        return None;
    }
    let s = pos.size;
    let e = pos.avg_entry_price;
    let b = account.balance;
    let im = pos.initial_margin;

    match pos.side {
        Side::Buy => {
            let denom = s * (1.0 - mmr);
            if denom < 1e-12 {
                return None;
            }
            let p = (s * e - b - im) / denom;
            if p.is_finite() && p > 0.0 && p <= e {
                Some(p)
            } else {
                None
            }
        }
        Side::Sell => {
            let denom = s * (1.0 + mmr);
            if denom < 1e-12 {
                return None;
            }
            let p = (b + im + s * e) / denom;
            if p.is_finite() && p >= e {
                Some(p)
            } else {
                None
            }
        }
    }
}

fn solve_lp_binary_search(
    account: &Account,
    pos: &Position,
    tiers: &MarginTierTable,
) -> Option<f64> {
    let margin_at = |price: f64| -> f64 {
        let mb = account.balance
            + pos.initial_margin
            + match pos.side {
                Side::Buy => (price - pos.avg_entry_price) * pos.size,
                Side::Sell => (pos.avg_entry_price - price) * pos.size,
            };
        let mm = tiers.maintenance_margin(pos.size * price);
        mb - mm
    };

    match pos.side {
        Side::Buy => {
            let entry = pos.avg_entry_price;
            if margin_at(entry) <= 0.0 {
                return Some(entry);
            }
            let mut lo = 0.0;
            let mut hi = entry;
            if margin_at(lo) > 0.0 {
                return None;
            }
            for _ in 0..64 {
                let mid = (lo + hi) * 0.5;
                if margin_at(mid) > 0.0 {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            Some(hi)
        }
        Side::Sell => {
            let entry = pos.avg_entry_price;
            if margin_at(entry) <= 0.0 {
                return Some(entry);
            }
            let mut lo = entry;
            let mut hi = entry * 4.0 + 1.0;
            while margin_at(hi) > 0.0 && hi < 1e12 {
                hi *= 2.0;
            }
            if margin_at(hi) > 0.0 {
                return None;
            }
            for _ in 0..64 {
                let mid = (lo + hi) * 0.5;
                if margin_at(mid) > 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            Some(hi)
        }
    }
}

/// Margin call: Account MMR ≥ 80% (до порога ликвидации).
pub fn is_margin_call(
    account: &Account,
    focus_symbol: &str,
    mark: f64,
    tiers: &MarginTierTable,
) -> bool {
    if is_account_liquidated_fast(account, focus_symbol, mark, tiers) {
        return false;
    }
    let snap = uta_snapshot(account, focus_symbol, mark, tiers);
    snap.account_mmr >= 0.8
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Side;

    fn max_long_account() -> Account {
        let mut account = Account::new(1_000.0);
        account.balance = 0.0;
        let pos = account.position_mut("BTCUSDT", Side::Buy);
        pos.size = 200.0;
        pos.avg_entry_price = 50.0;
        pos.initial_margin = 1_000.0;
        account
    }

    #[test]
    fn test_max_long_cross_lp_near_10pct_drop() {
        let account = max_long_account();
        let tiers = MarginTierTable::btc_usdt();
        let lp = cross_liquidation_price(&account, "BTCUSDT", 50.0, &tiers).unwrap();
        assert!((lp - 45.226).abs() < 0.05);
    }

    #[test]
    fn test_closed_form_matches_binary_for_tier1() {
        let account = max_long_account();
        let tiers = MarginTierTable::btc_usdt();
        let pos = account.positions.get("BTCUSDT").unwrap();
        let closed = solve_lp_closed_form(&account, pos, &tiers).unwrap();
        let binary = solve_lp_binary_search(&account, pos, &tiers).unwrap();
        assert!((closed - binary).abs() < 1e-6);
    }

    #[test]
    fn test_fast_mode_matches_full_on_liquidation() {
        let account = max_long_account();
        let tiers = MarginTierTable::btc_usdt();
        let full = check_liquidation(&account, "BTCUSDT", 45.0, &tiers, LiquidationCheckMode::Full);
        let fast = check_liquidation(&account, "BTCUSDT", 45.0, &tiers, LiquidationCheckMode::Fast);
        assert!(full.should_liquidate);
        assert!(fast.should_liquidate);
    }

    #[test]
    fn test_liquidates_when_mark_below_cross_lp() {
        let account = max_long_account();
        let tiers = MarginTierTable::btc_usdt();
        let check = check_liquidation(
            &account,
            "BTCUSDT",
            45.0,
            &tiers,
            LiquidationCheckMode::Full,
        );
        assert!(check.should_liquidate);
    }

    #[test]
    fn test_small_position_not_liquidated_with_free_wallet() {
        let mut account = Account::new(1_000.0);
        account.balance = 950.0;
        let pos = account.position_mut("BTCUSDT", Side::Buy);
        pos.size = 10.0;
        pos.avg_entry_price = 50.0;
        pos.initial_margin = 50.0;
        let tiers = MarginTierTable::btc_usdt();
        let check = check_liquidation(
            &account,
            "BTCUSDT",
            44.0,
            &tiers,
            LiquidationCheckMode::Full,
        );
        assert!(!check.should_liquidate);
    }
}
