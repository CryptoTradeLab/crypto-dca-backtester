//! # manager.rs — применение сделок к счёту
//!
//! PortfolioManager принимает Fill от ExecutionSimulator и обновляет Account.
//! На каждую свечу также пересчитывает unrealized PnL всех позиций.
//!
//! ## Модель счёта (Bybit UTA Cross, USDT-perp)
//! - IM = notional / leverage при открытии
//! - MM по тирам: `margin_tiers`
//! - Ликвидация: `liquidation` (Account MMR ≥ 100% или cross LP)

use crate::portfolio::liquidation::{
    check_liquidation, cross_liquidation_price, is_margin_call, LiquidationCheckMode,
};
use crate::portfolio::margin_tiers::MarginTierTable;
use crate::portfolio::uta_margin::{position_maintenance_margin, uta_snapshot, UtaSnapshot};
use crate::types::{
    Account, BacktesterError, EquityPoint, Fill, MarketPrice, Position, Result, Side,
};
use uuid::Uuid;

pub struct PortfolioManager {
    pub account: Account,
    initial_balance: f64,
    peak_equity: f64,
    leverage: f64,
    /// Торговый символ (для таблицы тиров MM)
    symbol: String,
    tiers: MarginTierTable,
    liquidated: bool,
    /// Счётчик изменений маржи (fill/funding) для инвалидации кэша LP.
    margin_revision: u64,
    /// Кэш cross LP: (symbol, revision, price).
    cached_lp: Option<(String, u64, f64)>,
    /// Режим проверки ликвидации (Fast для оптимизатора).
    liquidation_mode: LiquidationCheckMode,
    /// Fill ликвидации для UI (забирается движком через `take_liquidation_fill`).
    liquidation_fill: Option<Fill>,
    /// Equity на момент открытия текущего цикла (первый fill после flat).
    cycle_reference_equity: Option<f64>,
    /// Накопленная загрузка депозита в текущем цикле (% от equity на старте цикла).
    cycle_exposure_pct: f64,
}

impl PortfolioManager {
    /// Создать менеджер с начальным балансом и плечом (BTC-тиры по умолчанию).
    pub fn new(initial_balance: f64, leverage: f64) -> Self {
        Self::with_symbol(initial_balance, leverage, "BTCUSDT")
    }

    /// Создать менеджер с таблицей тиров для символа.
    pub fn with_symbol(initial_balance: f64, leverage: f64, symbol: &str) -> Self {
        PortfolioManager {
            account: Account::new(initial_balance),
            initial_balance,
            peak_equity: initial_balance,
            leverage: leverage.max(1.0),
            symbol: symbol.to_string(),
            tiers: MarginTierTable::for_symbol(symbol),
            liquidated: false,
            margin_revision: 0,
            cached_lp: None,
            liquidation_mode: LiquidationCheckMode::Full,
            liquidation_fill: None,
            cycle_reference_equity: None,
            cycle_exposure_pct: 0.0,
        }
    }

    /// Задать режим проверки ликвидации (Fast — для оптимизатора).
    pub fn set_liquidation_mode(&mut self, mode: LiquidationCheckMode) {
        self.liquidation_mode = mode;
    }

    /// Инвалидировать кэш LP после funding или внешних изменений баланса.
    pub fn invalidate_margin_cache(&mut self) {
        self.margin_revision = self.margin_revision.wrapping_add(1);
    }

    fn bump_margin_after_change(&mut self) {
        self.invalidate_margin_cache();
    }

    /// Есть ли хотя бы одна непустая позиция.
    fn has_any_open_position(&self) -> bool {
        self.account
            .positions
            .values()
            .any(|p| !p.is_empty())
    }

    /// Добавить вклад fill в загрузку депозита текущего цикла.
    fn add_cycle_exposure(&mut self, fill: &Fill, trade_value: f64) {
        if self.cycle_reference_equity.is_none() {
            self.cycle_reference_equity = Some(
                self.account.equity_at_price(&fill.symbol, fill.fill_price),
            );
            self.cycle_exposure_pct = 0.0;
        }
        let Some(ref_eq) = self.cycle_reference_equity else {
            return;
        };
        if ref_eq > 0.0 {
            self.cycle_exposure_pct += trade_value / ref_eq * 100.0;
        }
    }

    /// Сбросить загрузку депозита после закрытия цикла.
    fn reset_cycle_exposure(&mut self) {
        self.cycle_reference_equity = None;
        self.cycle_exposure_pct = 0.0;
    }

    /// Уменьшить загрузку пропорционально закрытой части позиции.
    fn scale_cycle_exposure(&mut self, remaining_ratio: f64) {
        self.cycle_exposure_pct *= remaining_ratio.clamp(0.0, 1.0);
        if self.cycle_exposure_pct < 1e-10 {
            self.reset_cycle_exposure();
        }
    }
    /// Есть ли открытая позиция по символу.
    pub fn has_open_position(&self, symbol: &str) -> bool {
        self.account
            .positions
            .get(symbol)
            .is_some_and(|p| !p.is_empty())
    }

    /// UTA-снимок портфеля при цене маркировки.
    pub fn uta_snapshot(&self, focus_symbol: &str, mark: f64) -> UtaSnapshot {
        uta_snapshot(&self.account, focus_symbol, mark, &self.tiers)
    }

    /// Maintenance Margin позиции (Bybit tier formula).
    pub fn maintenance_margin(&self, pos: &Position, mark: f64) -> f64 {
        position_maintenance_margin(pos, mark, &self.tiers)
    }

    /// Cross liquidation price для символа (кэшируется до следующего fill/funding).
    pub fn liquidation_price(&mut self, symbol: &str) -> Option<f64> {
        let pos = self.account.positions.get(symbol)?;
        if pos.is_empty() {
            return None;
        }
        if let Some((sym, rev, lp)) = &self.cached_lp {
            if sym == symbol && *rev == self.margin_revision {
                return Some(*lp);
            }
        }
        let mark = pos.avg_entry_price;
        let lp = cross_liquidation_price(&self.account, symbol, mark, &self.tiers)?;
        self.cached_lp = Some((symbol.to_string(), self.margin_revision, lp));
        Some(lp)
    }

    /// Проверка ликвидации UTA при заданной цене.
    pub fn should_liquidate_at_price(&self, focus_symbol: &str, mark: f64) -> bool {
        check_liquidation(
            &self.account,
            focus_symbol,
            mark,
            &self.tiers,
            LiquidationCheckMode::Full,
        )
        .should_liquidate
    }

    /// Margin call: Account MMR ≥ 80%.
    pub fn is_margin_call(&self, symbol: &str, mark: f64) -> bool {
        is_margin_call(&self.account, symbol, mark, &self.tiers)
    }

    /// Счёт уже ликвидирован (торговля остановлена).
    pub fn is_liquidated(&self) -> bool {
        self.liquidated
    }

    /// Забрать синтетический Fill ликвидации (если ещё не передан в движок).
    pub fn take_liquidation_fill(&mut self) -> Option<Fill> {
        self.liquidation_fill.take()
    }

    /// Начальная маржа для номинала позиции.
    fn margin_for_notional(&self, notional: f64) -> f64 {
        notional / self.leverage
    }

    /// Проверить, можно ли применить fill без изменения счёта.
    pub fn can_apply_fill(&self, fill: &Fill) -> bool {
        if self.liquidated {
            return false;
        }

        if self.account.balance < fill.commission {
            return false;
        }

        let trade_value = fill.fill_price * fill.quantity;
        let balance_after_commission = self.account.balance - fill.commission;

        if let Some(pos) = self.account.positions.get(&fill.symbol) {
            if !pos.is_empty() {
                return match (pos.side, fill.side) {
                    (Side::Buy, Side::Buy) | (Side::Sell, Side::Sell) => {
                        balance_after_commission >= self.margin_for_notional(trade_value)
                    }
                    (Side::Buy, Side::Sell) | (Side::Sell, Side::Buy) => true,
                };
            }
        }

        balance_after_commission >= self.margin_for_notional(trade_value)
    }

    /// Применить исполненную сделку к счёту.
    pub fn apply_fill(&mut self, fill: &Fill) -> Result<()> {
        if self.account.balance < fill.commission {
            return Err(BacktesterError::InsufficientBalance {
                needed: fill.commission,
                available: self.account.balance,
            });
        }
        self.account.balance -= fill.commission;
        self.account.total_commission += fill.commission;

        let trade_value = fill.fill_price * fill.quantity;

        let result = if let Some(pos) = self.account.positions.get(&fill.symbol) {
            if !pos.is_empty() {
                match (pos.side, fill.side) {
                    (Side::Buy, Side::Buy) => self.add_to_long(fill, trade_value),
                    (Side::Buy, Side::Sell) => self.close_long(fill),
                    (Side::Sell, Side::Sell) => self.add_to_short(fill, trade_value),
                    (Side::Sell, Side::Buy) => self.close_short(fill),
                }
            } else {
                match fill.side {
                    Side::Buy => self.open_long(fill, trade_value),
                    Side::Sell => self.open_short(fill, trade_value),
                }
            }
        } else {
            match fill.side {
                Side::Buy => self.open_long(fill, trade_value),
                Side::Sell => {
                    // Каскад TP: позиция уже закрыта — TP не должен открывать
                    // новую позицию (phantom short для Long grid / phantom long
                    // для Short grid). Открываем только если fill — это не TP.
                    let is_tp = fill
                        .label
                        .as_deref()
                        .map_or(false, |l| l.starts_with("TP"));
                    if is_tp {
                        Ok(())
                    } else {
                        self.open_short(fill, trade_value)
                    }
                }
            }
        };

        if result.is_ok() {
            self.bump_margin_after_change();
        }
        result
    }

    /// Открыть long-позицию (блокируем initial margin).
    fn open_long(&mut self, fill: &Fill, trade_value: f64) -> Result<()> {
        let margin = self.margin_for_notional(trade_value);
        if self.account.balance < margin {
            return Err(BacktesterError::InsufficientBalance {
                needed: margin,
                available: self.account.balance,
            });
        }
        let ref_equity = self.account.equity_at_price(&fill.symbol, fill.fill_price);
        self.account.balance -= margin;
        self.cycle_reference_equity = Some(ref_equity);
        self.cycle_exposure_pct = trade_value / ref_equity * 100.0;
        let pos = self.account.position_mut(&fill.symbol, Side::Buy);
        pos.avg_entry_price = fill.fill_price;
        pos.size = fill.quantity;
        pos.initial_margin = margin;
        Ok(())
    }

    /// Докупка long.
    fn add_to_long(&mut self, fill: &Fill, trade_value: f64) -> Result<()> {
        let margin = self.margin_for_notional(trade_value);
        if self.account.balance < margin {
            return Err(BacktesterError::InsufficientBalance {
                needed: margin,
                available: self.account.balance,
            });
        }
        self.account.balance -= margin;
        self.add_cycle_exposure(fill, trade_value);
        let pos = self.account.position_mut(&fill.symbol, Side::Buy);
        let total_value = pos.avg_entry_price * pos.size + trade_value;
        pos.size += fill.quantity;
        pos.avg_entry_price = total_value / pos.size;
        pos.initial_margin += margin;
        Ok(())
    }

    /// Закрытие long (полное или частичное).
    fn close_long(&mut self, fill: &Fill) -> Result<()> {
        let pos = match self.account.positions.get_mut(&fill.symbol) {
            Some(p) if !p.is_empty() => p,
            // Позиция уже закрыта (каскад TP) — ничего не делаем
            _ => return Ok(()),
        };

        let close_qty = fill.quantity.min(pos.size);
        let size_before = pos.size;
        let realized = (fill.fill_price - pos.avg_entry_price) * close_qty;
        let margin_release = if size_before > 0.0 {
            pos.initial_margin * (close_qty / size_before)
        } else {
            0.0
        };

        pos.size -= close_qty;
        pos.initial_margin -= margin_release;
        pos.realized_pnl += realized;

        self.account.balance += margin_release + realized;
        self.account.total_realized_pnl += realized;

        let remaining_ratio = if size_before > 0.0 {
            pos.size / size_before
        } else {
            0.0
        };
        let is_empty = pos.is_empty();
        if is_empty {
            self.account.positions.remove(&fill.symbol);
        }
        if is_empty {
            self.reset_cycle_exposure();
        } else {
            self.scale_cycle_exposure(remaining_ratio);
        }
        Ok(())
    }

    /// Открыть short-позицию (блокируем initial margin).
    fn open_short(&mut self, fill: &Fill, trade_value: f64) -> Result<()> {
        let margin = self.margin_for_notional(trade_value);
        if self.account.balance < margin {
            return Err(BacktesterError::InsufficientBalance {
                needed: margin,
                available: self.account.balance,
            });
        }
        let ref_equity = self.account.equity_at_price(&fill.symbol, fill.fill_price);
        self.account.balance -= margin;
        self.cycle_reference_equity = Some(ref_equity);
        self.cycle_exposure_pct = trade_value / ref_equity * 100.0;
        let pos = self.account.position_mut(&fill.symbol, Side::Sell);
        pos.avg_entry_price = fill.fill_price;
        pos.size = fill.quantity;
        pos.initial_margin = margin;
        Ok(())
    }

    /// Добавить к short.
    fn add_to_short(&mut self, fill: &Fill, trade_value: f64) -> Result<()> {
        let margin = self.margin_for_notional(trade_value);
        if self.account.balance < margin {
            return Err(BacktesterError::InsufficientBalance {
                needed: margin,
                available: self.account.balance,
            });
        }
        self.account.balance -= margin;
        self.add_cycle_exposure(fill, trade_value);
        let pos = self.account.position_mut(&fill.symbol, Side::Sell);
        let total_value = pos.avg_entry_price * pos.size + trade_value;
        pos.size += fill.quantity;
        pos.avg_entry_price = total_value / pos.size;
        pos.initial_margin += margin;
        Ok(())
    }

    /// Закрытие short (полное или частичное).
    fn close_short(&mut self, fill: &Fill) -> Result<()> {
        let pos = match self.account.positions.get_mut(&fill.symbol) {
            Some(p) if !p.is_empty() => p,
            // Позиция уже закрыта (каскад TP) — ничего не делаем
            _ => return Ok(()),
        };

        let close_qty = fill.quantity.min(pos.size);
        let size_before = pos.size;
        let realized = (pos.avg_entry_price - fill.fill_price) * close_qty;
        let margin_release = if size_before > 0.0 {
            pos.initial_margin * (close_qty / size_before)
        } else {
            0.0
        };

        pos.size -= close_qty;
        pos.initial_margin -= margin_release;
        pos.realized_pnl += realized;

        self.account.balance += margin_release + realized;
        self.account.total_realized_pnl += realized;

        let remaining_ratio = if size_before > 0.0 {
            pos.size / size_before
        } else {
            0.0
        };
        let is_empty = pos.is_empty();
        if is_empty {
            self.account.positions.remove(&fill.symbol);
        }
        if is_empty {
            self.reset_cycle_exposure();
        } else {
            self.scale_cycle_exposure(remaining_ratio);
        }
        Ok(())
    }

    /// Проверить ликвидацию по цене маркировки (внутрисвечной шаг движка).
    ///
    /// # Возвращает
    /// `true`, если ликвидация произошла на этом шаге.
    pub fn try_liquidate_at_mark(&mut self, mp: &MarketPrice, mark: f64) -> bool {
        if self.liquidated {
            return true;
        }
        if !self.has_open_position(&mp.symbol) {
            return false;
        }
        let check = check_liquidation(
            &self.account,
            &mp.symbol,
            mark,
            &self.tiers,
            self.liquidation_mode,
        );
        if !check.should_liquidate {
            return false;
        }
        let liq_price = check.liquidation_price.unwrap_or(mark);
        self.force_liquidate(mp, liq_price);
        true
    }

    /// Точка эквити после ликвидации (equity=0, drawdown=100%).
    pub fn liquidated_equity_point(&self, timestamp: i64) -> EquityPoint {
        EquityPoint {
            timestamp,
            equity: 0.0,
            drawdown_pct: if self.peak_equity > 0.0 { 100.0 } else { 0.0 },
            exposure_pct: 0.0,
        }
    }

    /// Загрузка депозита текущего цикла (% от equity на старте цикла).
    fn exposure_pct(&self) -> f64 {
        if !self.has_any_open_position() {
            return 0.0;
        }
        self.cycle_exposure_pct.max(0.0)
    }

    /// Пересчитать unrealized PnL и вернуть EquityPoint.
    ///
    /// Ликвидацию здесь не проверяем: движок уже сделал open + adverse extreme
    /// (`check_liquidation_at_mark` / `check_liquidation_from_candle`) до вызова.
    /// Повторный UTA-снимок на тех же ценах только жрал CPU.
    pub fn on_candle(&mut self, mp: &MarketPrice) -> EquityPoint {
        if self.liquidated {
            return self.liquidated_equity_point(mp.timestamp);
        }

        if let Some(pos) = self.account.positions.get_mut(&mp.symbol) {
            pos.update_pnl(mp.candle.close);
        }

        let equity = self.account.equity_at_price(&mp.symbol, mp.candle.close);

        if equity > self.peak_equity {
            self.peak_equity = equity;
        }

        let drawdown_pct = if self.peak_equity > 0.0 {
            (self.peak_equity - equity) / self.peak_equity * 100.0
        } else {
            0.0
        };

        if !self.has_any_open_position() {
            self.reset_cycle_exposure();
        }

        let exposure_pct = self.exposure_pct();

        EquityPoint {
            timestamp: mp.timestamp,
            equity,
            drawdown_pct,
            exposure_pct,
        }
    }

    /// Проверка ликвидации по экстремумам свечи (для тестов / ручных вызовов).
    #[cfg(test)]
    fn try_liquidate_from_candle(&mut self, mp: &MarketPrice) -> bool {
        let pos = match self.account.positions.get(&mp.symbol) {
            Some(pos) if !pos.is_empty() => pos.side,
            _ => return false,
        };

        let adverse_prices = match pos {
            Side::Buy => [mp.candle.low, mp.candle.close],
            Side::Sell => [mp.candle.high, mp.candle.close],
        };

        for &price in &adverse_prices {
            if self.try_liquidate_at_mark(mp, price) {
                return true;
            }
        }
        false
    }

    /// Принудительная ликвидация: все позиции закрыты, баланс обнулён (штраф биржи MVP).
    fn force_liquidate(&mut self, mp: &MarketPrice, mark_price: f64) {
        if let Some(pos) = self.account.positions.get(&mp.symbol) {
            if !pos.is_empty() {
                let close_side = match pos.side {
                    Side::Buy => Side::Sell,
                    Side::Sell => Side::Buy,
                };
                self.liquidation_fill = Some(Fill {
                    order_id: Uuid::new_v4(),
                    symbol: mp.symbol.clone(),
                    side: close_side,
                    fill_price: mark_price,
                    quantity: pos.size,
                    commission: 0.0,
                    filled_at: mp.timestamp,
                    label: Some("liq".into()),
                });
            }
        }

        for pos in self.account.positions.values() {
            let unrealized = match pos.side {
                Side::Buy => (mark_price - pos.avg_entry_price) * pos.size,
                Side::Sell => (pos.avg_entry_price - mark_price) * pos.size,
            };
            self.account.total_realized_pnl += unrealized;
        }
        self.account.positions.clear();
        self.account.balance = 0.0;
        self.reset_cycle_exposure();
        self.liquidated = true;
        self.bump_margin_after_change();
    }

    pub fn initial_balance(&self) -> f64 {
        self.initial_balance
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Fill, Side};
    use uuid::Uuid;

    fn make_fill(side: Side, price: f64, qty: f64, commission: f64) -> Fill {
        Fill {
            order_id: Uuid::new_v4(),
            symbol: "BTCUSDT".into(),
            side,
            fill_price: price,
            quantity: qty,
            commission,
            filled_at: 0,
            label: None,
        }
    }

    fn make_mp(price: f64, low: f64, high: f64, ts: i64) -> MarketPrice {
        MarketPrice {
            symbol: "BTCUSDT".into(),
            timestamp: ts,
            candle: crate::types::Candle {
                symbol: "BTCUSDT".into(),
                open_time: ts,
                open: price,
                high,
                low,
                close: price,
                volume: 1.0,
            },
        }
    }

    /// Максимальная long-позиция: весь баланс заблокирован в IM.
    fn open_max_long(pm: &mut PortfolioManager) {
        pm.apply_fill(&make_fill(Side::Buy, 50.0, 200.0, 0.0)).unwrap();
        assert!((pm.account.balance).abs() < 1e-10);
        assert!((pm.account.positions["BTCUSDT"].initial_margin - 1_000.0).abs() < 0.01);
    }

    #[test]
    fn test_buy_reduces_balance_by_margin() {
        let mut pm = PortfolioManager::new(10_000.0, 10.0);
        let fill = make_fill(Side::Buy, 50_000.0, 0.1, 5.0);
        pm.apply_fill(&fill).unwrap();
        // notional 5000, margin 500
        assert!((pm.account.balance - 9495.0).abs() < 0.01);
    }

    #[test]
    fn test_sell_realizes_pnl() {
        let mut pm = PortfolioManager::new(10_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Buy, 50_000.0, 0.1, 0.0))
            .unwrap();
        pm.apply_fill(&make_fill(Side::Sell, 55_000.0, 0.1, 0.0))
            .unwrap();
        assert!((pm.account.total_realized_pnl - 500.0).abs() < 0.01);
    }

    #[test]
    fn test_open_short_via_sell() {
        let mut pm = PortfolioManager::new(10_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Sell, 50_000.0, 0.1, 5.0))
            .unwrap();

        let pos = pm.account.position("BTCUSDT").unwrap();
        assert_eq!(pos.side, Side::Sell);
        assert!((pos.size - 0.1).abs() < 1e-10);
        assert!((pos.initial_margin - 500.0).abs() < 0.01);
        assert!((pm.account.balance - 9495.0).abs() < 0.01);
    }

    #[test]
    fn test_close_short_realizes_pnl() {
        let mut pm = PortfolioManager::new(10_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Sell, 50_000.0, 0.1, 0.0))
            .unwrap();
        pm.apply_fill(&make_fill(Side::Buy, 45_000.0, 0.1, 0.0))
            .unwrap();
        assert!((pm.account.total_realized_pnl - 500.0).abs() < 0.01);
    }

    #[test]
    fn test_insufficient_balance() {
        let mut pm = PortfolioManager::new(100.0, 10.0);
        let fill = make_fill(Side::Buy, 50_000.0, 1.0, 0.0);
        assert!(!pm.can_apply_fill(&fill));
        assert!(pm.apply_fill(&fill).is_err());
    }

    #[test]
    fn test_equity_unchanged_on_long_entry() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Buy, 50.0, 10.0, 0.0))
            .unwrap();
        let eq = pm.account.equity_at_price("BTCUSDT", 50.0);
        assert!((eq - 1_000.0).abs() < 0.01);
    }

    #[test]
    fn test_equity_long_mark_to_market() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Buy, 50.0, 10.0, 0.0))
            .unwrap();
        let eq = pm.account.equity_at_price("BTCUSDT", 30.0);
        assert!((eq - 800.0).abs() < 0.01);
    }

    #[test]
    fn test_multiple_so_with_high_bo_pct() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        // BO ~50% notional → margin ~50
        pm.apply_fill(&make_fill(Side::Buy, 100.0, 5.0, 0.0)).unwrap();
        // SO1 same notional → ещё margin ~50, должно пройти
        pm.apply_fill(&make_fill(Side::Buy, 95.0, 5.26, 0.0))
            .unwrap();
        let pos = pm.account.position("BTCUSDT").unwrap();
        assert!(pos.size > 5.0);
    }

    #[test]
    fn test_maintenance_margin_calculation() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Buy, 50.0, 10.0, 0.0)).unwrap();
        let pos = pm.account.position("BTCUSDT").unwrap().clone();
        let mm = pm.maintenance_margin(&pos, 50.0);
        // tier-1: 500 × 0.005 = 2.5
        assert!((mm - 2.5).abs() < 0.01);
    }

    #[test]
    fn test_liquidation_price_long_max_leverage() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        open_max_long(&mut pm);
        let liq = pm.liquidation_price("BTCUSDT").unwrap();
        // 9000 / (200 × 0.995) ≈ 45.226
        assert!((liq - 45.226).abs() < 0.05);
    }

    #[test]
    fn test_cross_lp_none_when_wallet_covers() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Buy, 50.0, 10.0, 0.0)).unwrap();
        assert!(pm.liquidation_price("BTCUSDT").is_none());
    }

    #[test]
    fn test_margin_call_on_high_account_mmr() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        open_max_long(&mut pm);
        assert!(!pm.is_margin_call("BTCUSDT", 46.0));
        assert!(pm.is_margin_call("BTCUSDT", 45.26));
        assert!(!pm.should_liquidate_at_price("BTCUSDT", 45.26));
    }

    #[test]
    fn test_liquidation_on_candle_long() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        open_max_long(&mut pm);
        let liq = pm.liquidation_price("BTCUSDT").unwrap();
        let mp = make_mp(liq, liq - 0.5, liq + 0.5, 1_000);
        assert!(pm.try_liquidate_from_candle(&mp));
        let point = pm.on_candle(&mp);
        assert!(pm.account.positions.is_empty());
        assert!((pm.account.balance).abs() < 1e-10);
        assert!(pm.is_liquidated());
        assert!((point.equity).abs() < 1e-10);
        assert!((point.drawdown_pct - 100.0).abs() < 0.01);
    }

    #[test]
    fn test_liquidation_on_candle_short() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Sell, 50.0, 200.0, 0.0)).unwrap();
        let liq = pm.liquidation_price("BTCUSDT").unwrap();
        let mp = make_mp(liq, liq - 0.5, liq + 0.5, 2_000);
        assert!(pm.try_liquidate_from_candle(&mp));
        let point = pm.on_candle(&mp);
        assert!(pm.account.positions.is_empty());
        assert!((point.drawdown_pct - 100.0).abs() < 0.01);
    }

    #[test]
    fn test_small_position_no_liquidation_on_mild_drop() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Buy, 50.0, 10.0, 0.0)).unwrap();
        // −4% — collateral IM+unreal ещё выше MM
        let mp = make_mp(48.0, 47.5, 48.5, 3_000);
        let point = pm.on_candle(&mp);
        assert!(pm.account.positions.contains_key("BTCUSDT"));
        assert!(!pm.is_liquidated());
        assert!((point.equity - 980.0).abs() < 0.01);
    }

    #[test]
    fn test_cross_margin_small_position_survives_deep_drop() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Buy, 50.0, 10.0, 0.0)).unwrap();
        let mp = make_mp(44.0, 43.5, 44.5, 3_000);
        pm.on_candle(&mp);
        assert!(!pm.is_liquidated(), "cross: свободный кошелёк покрывает просадку");
    }

    #[test]
    fn test_max_leverage_lab_liquidates_at_solved_price() {
        let mut pm = PortfolioManager::with_symbol(1_000.0, 10.0, "LABUSDT");
        let price = 3.148;
        let qty = (1_000.0 * 10.0) / price;
        let mut fill = make_fill(Side::Buy, price, qty, 0.0);
        fill.symbol = "LABUSDT".into();
        pm.apply_fill(&fill).unwrap();
        assert!(pm.account.balance.abs() < 1e-6);
        let liq = pm.liquidation_price("LABUSDT").unwrap();
        assert!(liq < price * 0.92, "при 10x LP ниже entry ~10%");
        assert!(pm.should_liquidate_at_price("LABUSDT", liq - 0.001));
    }

    #[test]
    fn test_try_liquidate_at_mark_blocks_further_fills() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        open_max_long(&mut pm);
        let liq = pm.liquidation_price("BTCUSDT").unwrap();
        let mp = make_mp(liq, liq, liq, 1);
        assert!(pm.try_liquidate_at_mark(&mp, liq));
        assert!(!pm.can_apply_fill(&make_fill(Side::Buy, 50.0, 1.0, 0.0)));
    }

    #[test]
    fn test_exposure_zero_without_position() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        let mp = make_mp(50.0, 49.0, 51.0, 1_000);
        let point = pm.on_candle(&mp);
        assert!((point.exposure_pct).abs() < 1e-10);
    }

    #[test]
    fn test_exposure_max_long_is_1000_pct() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        open_max_long(&mut pm);
        let mp = make_mp(50.0, 49.0, 51.0, 2_000);
        let point = pm.on_candle(&mp);
        assert!((point.exposure_pct - 1_000.0).abs() < 0.01);
    }

    #[test]
    fn test_exposure_accumulates_per_fill() {
        let mut pm = PortfolioManager::new(10_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Buy, 100.0, 100.0, 0.0)).unwrap();
        let mp = make_mp(100.0, 99.0, 101.0, 1_000);
        let p1 = pm.on_candle(&mp);
        assert!((p1.exposure_pct - 100.0).abs() < 0.1);
        pm.apply_fill(&make_fill(Side::Buy, 100.0, 100.0, 0.0)).unwrap();
        let p2 = pm.on_candle(&mp);
        assert!((p2.exposure_pct - 200.0).abs() < 0.1);
    }

    #[test]
    fn test_exposure_zero_after_liquidation() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        open_max_long(&mut pm);
        let liq = pm.liquidation_price("BTCUSDT").unwrap();
        let mp = make_mp(liq, liq - 0.5, liq + 0.5, 3_000);
        assert!(pm.try_liquidate_from_candle(&mp));
        let point = pm.on_candle(&mp);
        assert!(pm.is_liquidated());
        assert!((point.exposure_pct).abs() < 1e-10);
    }

    #[test]
    fn test_exposure_zero_after_close() {
        let mut pm = PortfolioManager::new(1_000.0, 10.0);
        pm.apply_fill(&make_fill(Side::Buy, 50.0, 10.0, 0.0)).unwrap();
        pm.apply_fill(&make_fill(Side::Sell, 55.0, 10.0, 0.0)).unwrap();
        let mp = make_mp(55.0, 54.0, 56.0, 4_000);
        let point = pm.on_candle(&mp);
        assert!((point.exposure_pct).abs() < 1e-10);
    }
}
