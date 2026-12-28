//! # uta_margin.rs — расчёты UTA Cross Margin (Bybit)
//!
//! - **Margin Balance** = Wallet Balance + Unrealized PnL (≈ equity счёта)
//! - **Account MMR** = Total Maintenance Margin / Margin Balance
//! - Ликвидация при Account MMR ≥ 100%
//!
//! Available Margin (ТЗ): Equity − Total IM − Unrealized Loss (без unrealized profit).

use crate::portfolio::margin_tiers::MarginTierTable;
use crate::types::{Account, Position, Side};

/// Снимок UTA-метрик на один момент времени
#[derive(Debug, Clone, Copy)]
pub struct UtaSnapshot {
    /// Wallet + unrealized (для ликвидации)
    pub margin_balance: f64,
    /// balance + IM + unrealized
    pub total_equity: f64,
    pub total_initial_margin: f64,
    pub total_maintenance_margin: f64,
    /// Свободный USDT (не заблокированный в IM)
    pub available_balance: f64,
    /// Available Margin по правилам ТЗ (для открытия новых позиций)
    pub available_margin: f64,
    /// Account Maintenance Margin Rate (≥ 1.0 → ликвидация)
    pub account_mmr: f64,
}

/// Рассчитать UTA-снимок портфеля при заданной цене маркировки фокус-символа.
pub fn uta_snapshot(
    account: &Account,
    focus_symbol: &str,
    focus_mark: f64,
    tiers: &MarginTierTable,
) -> UtaSnapshot {
    let mut total_im = 0.0;
    let mut total_mm = 0.0;
    let mut unrealized_total = 0.0;
    let mut unrealized_loss = 0.0;

    for pos in account.positions.values() {
        if pos.is_empty() {
            continue;
        }
        total_im += pos.initial_margin;
        let mark = mark_for(pos, focus_symbol, focus_mark);
        let upnl = unrealized_pnl(pos, mark);
        unrealized_total += upnl;
        if upnl < 0.0 {
            unrealized_loss += upnl.abs();
        }
        let value = pos.size * mark;
        total_mm += tiers.maintenance_margin(value);
    }

    let available_balance = account.balance;
    let margin_balance = available_balance + total_im + unrealized_total;
    let total_equity = margin_balance;
    let available_margin = (total_equity - total_im - unrealized_loss).max(0.0);

    let account_mmr = if margin_balance > 1e-12 {
        total_mm / margin_balance
    } else if total_mm > 0.0 {
        f64::INFINITY
    } else {
        0.0
    };

    UtaSnapshot {
        margin_balance,
        total_equity,
        total_initial_margin: total_im,
        total_maintenance_margin: total_mm,
        available_balance,
        available_margin,
        account_mmr,
    }
}

/// MM одной позиции по mark и таблице тиров.
pub fn position_maintenance_margin(pos: &Position, mark: f64, tiers: &MarginTierTable) -> f64 {
    if pos.is_empty() {
        return 0.0;
    }
    tiers.maintenance_margin(pos.size * mark)
}

fn mark_for(pos: &Position, focus_symbol: &str, focus_mark: f64) -> f64 {
    if pos.symbol == focus_symbol {
        focus_mark
    } else {
        pos.avg_entry_price
    }
}

fn unrealized_pnl(pos: &Position, mark: f64) -> f64 {
    match pos.side {
        Side::Buy => (mark - pos.avg_entry_price) * pos.size,
        Side::Sell => (pos.avg_entry_price - mark) * pos.size,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Account, Side};

    fn long_pos(size: f64, entry: f64, im: f64) -> Account {
        let mut account = Account::new(900.0);
        account.balance = 900.0;
        let pos = account.position_mut("BTCUSDT", Side::Buy);
        pos.size = size;
        pos.avg_entry_price = entry;
        pos.initial_margin = im;
        account
    }

    #[test]
    fn test_margin_balance_equals_equity() {
        let account = long_pos(10.0, 50.0, 100.0);
        let snap = uta_snapshot(&account, "BTCUSDT", 50.0, &MarginTierTable::btc_usdt());
        assert!((snap.margin_balance - 1_000.0).abs() < 0.01);
    }

    #[test]
    fn test_account_mmr_rises_on_loss() {
        let mut account = Account::new(1_000.0);
        account.balance = 0.0;
        let pos = account.position_mut("BTCUSDT", Side::Buy);
        pos.size = 200.0;
        pos.avg_entry_price = 50.0;
        pos.initial_margin = 1_000.0;
        let tiers = MarginTierTable::btc_usdt();
        let snap_loss =
            uta_snapshot(&account, "BTCUSDT", 46.0, &tiers);
        let snap_entry =
            uta_snapshot(&account, "BTCUSDT", 50.0, &tiers);
        assert!(snap_loss.account_mmr > snap_entry.account_mmr);
    }
}
