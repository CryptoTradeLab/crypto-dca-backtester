//! # gridbot.rs — Grid Bot FSM стратегия
//!
//! Точный порт Pine Script "GridBot FSM v3" в Rust.
//!
//! ## Конечный автомат (FSM)
//!
//! ```text
//! IDLE ──(withinWindow)──► WAIT_POSITION
//!                               │
//!                         (inPosition)
//!                               │
//!                               ▼
//!                         BUILD_GRID
//!                               │
//!                               ▼
//!                         PLACE_SO
//!                               │
//!                               ▼
//!                           ACTIVE ◄──────────────┐
//!                               │                  │
//!                    (wasInPosition && !inPosition) │
//!                               │                  │
//!                               ▼                  │
//!                         WAIT_CLOSE               │
//!                               │                  │
//!                    (!inPosition)                  │
//!                               │                  │
//!                               ▼                  │
//!                         CANCEL_SO                │
//!                               │                  │
//!                         allowCycle=true          │
//!                               │                  │
//!                             IDLE ────────────────┘
//! ```
//!
//! ## Ключевые особенности
//! - SO выставляются **по одному**: после BO → SO1, после SO1 → SO2, …
//!   (не все max_so сразу — меньше pending-ордеров, быстрее бэктест)
//! - TP переставляется только когда меняется средняя (BO/SO fill),
//!   а не на каждой свече
//! - SO строятся от фактической цены входа BO (не от close)
//! - Шаг SO масштабируется: step[i] = so_step_pct * step_scale^(i-1)
//! - Объём SO масштабируется: vol[i] = base_order_cash * volume_scale^(i-1)
//! - При срабатывании TP — отменяются все неисполненные SO
//! - Один цикл = BO + (SO*) + TP → следующий цикл

use crate::strategy::base::{Strategy, StrategyAction};
use crate::types::{
    Account, Fill, GridBotConfig, GridDirection, MarketPrice,
    Order, Side,
};
use uuid::Uuid;

// ─────────────────────────────────────────────
// FSM состояния
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// Ожидание — нет открытой позиции, готовы к новому циклу
    Idle,
    /// Base Order отправлен — ждём реального входа в позицию
    WaitPosition,
    /// Позиция открыта — строим массив уровней SO
    BuildGrid,
    /// Размещаем следующий SO (по одному: SO1, затем после fill — SO2, …)
    PlaceSo,
    /// Позиция активна — TP только при смене средней, ждём закрытия
    Active,
    /// TP исполнен — ждём полного закрытия позиции
    WaitClose,
    /// Отменяем все неисполненные SO, сбрасываем цикл
    CancelSo,
}

// ─────────────────────────────────────────────
// Уровень сетки
// ─────────────────────────────────────────────

#[derive(Debug, Clone)]
struct GridLevel {
    price: f64,
    quantity: f64,
    /// Ордер размещён?
    sent: bool,
    /// ID ордера (для отмены)
    order_id: Option<Uuid>,
    /// Ордер исполнен?
    filled: bool,
}

// ─────────────────────────────────────────────
// Grid Bot стратегия
// ─────────────────────────────────────────────

pub struct GridBotStrategy {
    config: GridBotConfig,

    state: State,

    /// Разрешён новый цикл?
    allow_cycle: bool,

    /// Была ли позиция на предыдущей свече (аналог wasInPosition)
    was_in_position: bool,

    /// Средняя цена входа BO (устанавливается после реального исполнения)
    base_price: Option<f64>,

    /// Текущая средняя цена позиции (обновляется при каждом Fill SO)
    avg_entry_price: Option<f64>,

    /// Текущий размер позиции в базовой валюте
    position_size: f64,

    /// Уровни Safety Orders
    grid: Vec<GridLevel>,

    /// ID текущего TP-ордера (чтобы не дублировать)
    tp_order_id: Option<Uuid>,

    /// TP нужно переставить (после BO/SO fill, когда изменилась средняя)
    tp_needs_update: bool,

    /// Накопленный realized PnL для расчёта equity внутри стратегии
    /// (в упрощённой модели MVP используем account.equity())
    cycle_count: usize,
}

impl GridBotStrategy {
    pub fn new(config: GridBotConfig) -> Self {
        GridBotStrategy {
            config,
            state: State::Idle,
            allow_cycle: true,
            was_in_position: false,
            base_price: None,
            avg_entry_price: None,
            position_size: 0.0,
            grid: Vec::new(),
            tp_order_id: None,
            tp_needs_update: false,
            cycle_count: 0,
        }
    }

    /// Текущая сторона сделки исходя из направления
    fn side(&self) -> Side {
        match self.config.direction {
            GridDirection::Long => Side::Buy,
            GridDirection::Short => Side::Sell,
        }
    }

    /// Сторона для закрытия позиции
    fn close_side(&self) -> Side {
        self.side().opposite()
    }

    /// Рассчитать цену TP от текущей средней цены
    fn tp_price(&self, avg_price: f64) -> f64 {
        let tp = self.config.take_profit_pct / 100.0;
        match self.config.direction {
            GridDirection::Long => avg_price * (1.0 + tp),
            GridDirection::Short => avg_price * (1.0 - tp),
        }
    }

    /// Обновить avg_entry_price после Fill
    fn update_avg_price(&mut self, fill_price: f64, fill_qty: f64) {
        match self.avg_entry_price {
            None => {
                self.avg_entry_price = Some(fill_price);
                self.position_size = fill_qty;
            }
            Some(avg) => {
                let total_value = avg * self.position_size + fill_price * fill_qty;
                self.position_size += fill_qty;
                self.avg_entry_price = Some(total_value / self.position_size);
            }
        }
    }

    /// Сбросить состояние после закрытия цикла
    fn reset_cycle(&mut self) {
        self.grid.clear();
        self.base_price = None;
        self.avg_entry_price = None;
        self.position_size = 0.0;
        self.tp_order_id = None;
        self.tp_needs_update = false;
        self.was_in_position = false;
        self.allow_cycle = true;
        self.state = State::Idle;
    }

    /// Индекс следующего невыставленного SO (или None, если все уже sent).
    fn next_unsent_so_index(&self) -> Option<usize> {
        self.grid.iter().position(|l| !l.sent)
    }

    /// Выставить следующий SO (ровно один) и вернуть PlaceOrder-действие.
    fn place_next_so(&mut self, symbol: &str) -> Option<StrategyAction> {
        let i = self.next_unsent_so_index()?;
        let side = self.side();
        let level = &self.grid[i];
        let order = Order::limit(symbol, side, level.price, level.quantity)
            .with_label(&format!("SO{}", i + 1));

        self.grid[i].order_id = Some(order.id);
        self.grid[i].sent = true;

        Some(StrategyAction::PlaceOrder(order))
    }

    /// Переставить TP от текущей средней цены (cancel + place).
    fn replace_tp(&mut self, symbol: &str, actions: &mut Vec<StrategyAction>) {
        let Some(avg) = self.avg_entry_price else {
            return;
        };
        if self.position_size <= 1e-10 {
            return;
        }

        let tp_price = self.tp_price(avg);

        if let Some(old_tp_id) = self.tp_order_id.take() {
            actions.push(StrategyAction::CancelOrder(old_tp_id));
        }

        let tp_order = Order::limit(
            symbol,
            self.close_side(),
            tp_price,
            self.position_size,
        )
        .with_label(&format!("TP +{:.1}%", self.config.take_profit_pct));

        self.tp_order_id = Some(tp_order.id);
        actions.push(StrategyAction::PlaceOrder(tp_order));
        self.tp_needs_update = false;
    }

    /// Построить массив уровней SO от base_price
    fn build_grid(&mut self, base_price: f64, equity: f64) {
        self.grid.clear();

        let mut prev_price = base_price;
        let base_cash = (self.config.base_order_pct / 100.0) * equity;

        for i in 1..=self.config.max_so {
            // Шаг масштабируется: step[i] = so_step_pct * step_scale^(i-1)
            let dev = (self.config.so_step_pct / 100.0)
                * self.config.so_step_scale.powi(i as i32 - 1);

            // Уровень цены
            let level = match self.config.direction {
                GridDirection::Long => prev_price * (1.0 - dev),
                GridDirection::Short => prev_price * (1.0 + dev),
            };

            // Объём масштабируется: vol[i] = base_cash * volume_scale^(i-1)
            let cash = base_cash * self.config.so_volume_scale.powi(i as i32 - 1);
            let qty = cash / level;

            self.grid.push(GridLevel {
                price: level,
                quantity: qty,
                sent: false,
                order_id: None,
                filled: false,
            });

            prev_price = level;
        }
    }
}

// ─────────────────────────────────────────────
// Strategy trait
// ─────────────────────────────────────────────

impl Strategy for GridBotStrategy {
    fn name(&self) -> &str {
        "GridBot FSM v3"
    }

    fn on_candle(&mut self, mp: &MarketPrice, account: &Account) -> Vec<StrategyAction> {
        let mut actions: Vec<StrategyAction> = Vec::new();

        // Синхронизируем размер позиции с портфелем (источник истины — Account)
        self.position_size = account
            .position(&mp.symbol)
            .map(|p| p.size)
            .unwrap_or(0.0);
        if self.position_size > 1e-10 {
            self.avg_entry_price = account
                .position(&mp.symbol)
                .map(|p| p.avg_entry_price);
        } else {
            self.avg_entry_price = None;
        }

        let in_position = self.position_size > 1e-10;
        let current_price = mp.candle.close;
        let equity = account.equity_at_price(&mp.symbol, current_price);

        // ── IDLE ──────────────────────────────────────────────────────────
        if self.state == State::Idle && self.allow_cycle {
            let qty = (self.config.base_order_pct / 100.0) * equity / current_price;

            let bo = Order::limit(&mp.symbol, self.side(), current_price, qty)
                .with_label("BO");

            actions.push(StrategyAction::PlaceOrder(bo));

            self.allow_cycle = false;
            self.state = State::WaitPosition;
        }

        // ── WAIT POSITION ─────────────────────────────────────────────────
        else if self.state == State::WaitPosition {
            if in_position {
                // BO исполнился — avg_entry_price уже обновлён в on_fill
                if let Some(bp) = self.avg_entry_price {
                    self.base_price = Some(bp);
                    self.build_grid(bp, equity);
                    self.state = State::BuildGrid;
                }
            }
        }

        // ── BUILD GRID → PLACE SO ─────────────────────────────────────────
        // BuildGrid в Pine Script — это один такт, сразу переходим к PlaceSo
        if self.state == State::BuildGrid {
            self.state = State::PlaceSo;
        }

        // ── PLACE SO ──────────────────────────────────────────────────────
        // Выставляем только первый SO (SO1). Остальные — по одному в on_fill
        // после исполнения предыдущего.
        if self.state == State::PlaceSo {
            if let Some(action) = self.place_next_so(&mp.symbol) {
                actions.push(action);
            }
            // TP от средней после BO — один раз при входе в Active
            self.tp_needs_update = true;
            self.state = State::Active;
        }

        // ── ACTIVE ────────────────────────────────────────────────────────
        // TP переставляем только когда изменилась средняя (BO/SO fill),
        // а не на каждой свече.
        if self.state == State::Active && in_position && self.tp_needs_update {
            self.replace_tp(&mp.symbol, &mut actions);
        }

        // ── ACTIVE → WAIT_CLOSE (позиция закрылась) ───────────────────────
        if self.state == State::Active && self.was_in_position && !in_position {
            self.state = State::WaitClose;
        }

        // ── WAIT CLOSE ────────────────────────────────────────────────────
        if self.state == State::WaitClose && !in_position {
            self.state = State::CancelSo;
        }

        // ── CANCEL SO ─────────────────────────────────────────────────────
        if self.state == State::CancelSo {
            // Отменяем все неисполненные SO
            for level in self.grid.iter() {
                if level.sent && !level.filled {
                    if let Some(id) = level.order_id {
                        actions.push(StrategyAction::CancelOrder(id));
                    }
                }
            }

            self.cycle_count += 1;
            tracing::info!("GridBot: цикл {} завершён, equity = {:.2}", self.cycle_count, equity);

            self.reset_cycle();
        }

        // ── FAILSAFE ──────────────────────────────────────────────────────
        // Если позиция пропала в неожиданный момент — сбрасываем
        if matches!(self.state, State::WaitPosition | State::BuildGrid | State::PlaceSo)
            && self.was_in_position
            && !in_position
        {
            tracing::warn!("GridBot: failsafe — позиция закрылась в состоянии {:?}", self.state);
            for level in self.grid.iter() {
                if let Some(id) = level.order_id {
                    actions.push(StrategyAction::CancelOrder(id));
                }
            }
            self.reset_cycle();
        }

        // Обновляем трекер позиции (аналог wasInPosition в Pine Script)
        self.was_in_position = in_position;

        actions
    }

    fn on_fill(&mut self, fill: &Fill, _account: &Account) -> Vec<StrategyAction> {
        let label = fill.label.as_deref().unwrap_or("");
        let mut actions: Vec<StrategyAction> = Vec::new();

        if label == "BO" || label.starts_with("SO") {
            // Обновляем среднюю цену позиции
            self.update_avg_price(fill.fill_price, fill.quantity);
            self.tp_needs_update = true;

            if label.starts_with("SO") {
                for level in self.grid.iter_mut() {
                    if level.order_id == Some(fill.order_id) {
                        level.filled = true;
                        break;
                    }
                }

                // Следующий SO — только после fill предыдущего
                if let Some(action) = self.place_next_so(&fill.symbol) {
                    actions.push(action);
                }

                // Средняя изменилась → сразу переставляем TP (каскад на той же свече)
                self.replace_tp(&fill.symbol, &mut actions);
            }
            // После BO: SO1 + TP выставит on_candle (PlaceSo → Active)
        } else if label.starts_with("TP") {
            // TP исполнился — отменяем все неисполненные SO сразу (как реальный бот).
            for level in self.grid.iter() {
                if level.sent && !level.filled {
                    if let Some(id) = level.order_id {
                        actions.push(StrategyAction::CancelOrder(id));
                    }
                }
            }

            self.position_size = (self.position_size - fill.quantity).max(0.0);
            let full_close = self.position_size < 1e-10;

            if full_close {
                // Clear the previous position before the next on_candle can place a BO.
                self.reset_cycle();
                self.cycle_count += 1;
            }
        }

        actions
    }
}

// ─────────────────────────────────────────────
// Тесты
// ─────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Account, Candle, GridBotConfig, GridDirection, MarketPrice, OrderType};

    fn default_config() -> GridBotConfig {
        GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 2.0,
            take_profit_pct: 1.0,
            max_so: 3,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }
    }

    fn make_mp(price: f64, ts: i64) -> MarketPrice {
        MarketPrice {
            symbol: "BTCUSDT".into(),
            timestamp: ts,
            candle: Candle {
                symbol: "BTCUSDT".into(),
                open_time: ts,
                open: price,
                high: price + 100.0,
                low: price - 100.0,
                close: price,
                volume: 1.0,
            },
        }
    }

    #[test]
    fn test_idle_places_bo() {
        let mut strategy = GridBotStrategy::new(default_config());
        let account = Account::new(10_000.0);
        let actions = strategy.on_candle(&make_mp(50_000.0, 1), &account);

        assert_eq!(actions.len(), 1);
        match &actions[0] {
            StrategyAction::PlaceOrder(o) => {
                assert_eq!(o.label.as_deref(), Some("BO"));
                assert_eq!(o.side, Side::Buy);
                assert_eq!(o.order_type, OrderType::Limit);
                assert_eq!(o.price, Some(50_000.0));
            }
            _ => panic!("Ожидался PlaceOrder BO"),
        }
        assert_eq!(strategy.state, State::WaitPosition);
        assert!(!strategy.allow_cycle);
    }

    #[test]
    fn test_build_grid_levels() {
        let config = GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 2.0,
            take_profit_pct: 1.0,
            max_so: 3,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        };
        let mut strategy = GridBotStrategy::new(config);
        strategy.build_grid(50_000.0, 10_000.0);

        assert_eq!(strategy.grid.len(), 3);

        // SO1: 50000 * (1 - 0.01) = 49500
        assert!((strategy.grid[0].price - 49_500.0).abs() < 1.0);

        // SO2: 49500 * (1 - 0.011) = 49500 * 0.989 = 48955.5
        assert!((strategy.grid[1].price - 48_955.5).abs() < 1.0);

        // Объём SO2 = base_cash * 1.3^1
        let base_cash = 0.02 * 10_000.0; // = 200 USDT
        let expected_vol_so2 = base_cash * 1.3;
        assert!((strategy.grid[1].quantity * strategy.grid[1].price - expected_vol_so2).abs() < 1.0);
    }

    #[test]
    fn test_tp_price_long() {
        let strategy = GridBotStrategy::new(default_config());
        let tp = strategy.tp_price(50_000.0);
        assert!((tp - 50_500.0).abs() < 0.01); // 50000 * 1.01 = 50500
    }

    #[test]
    fn test_tp_price_short() {
        let config = GridBotConfig {
            direction: GridDirection::Short,
            ..default_config()
        };
        let strategy = GridBotStrategy::new(config);
        let tp = strategy.tp_price(50_000.0);
        assert!((tp - 49_500.0).abs() < 0.01); // 50000 * 0.99 = 49500
    }

    #[test]
    fn test_avg_price_update() {
        let mut strategy = GridBotStrategy::new(default_config());

        // Первая покупка: 0.1 BTC @ 50000
        strategy.update_avg_price(50_000.0, 0.1);
        assert!((strategy.avg_entry_price.unwrap() - 50_000.0).abs() < 0.01);

        // Вторая покупка: 0.2 BTC @ 48000
        // avg = (50000*0.1 + 48000*0.2) / 0.3 = (5000 + 9600) / 0.3 = 48666.67
        strategy.update_avg_price(48_000.0, 0.2);
        assert!((strategy.avg_entry_price.unwrap() - 48_666.67).abs() < 1.0);
    }

    /// После BO в PlaceSo выставляется только SO1, не все max_so сразу.
    #[test]
    fn test_place_so_only_first() {
        let mut strategy = GridBotStrategy::new(default_config());
        strategy.build_grid(50_000.0, 10_000.0);
        strategy.avg_entry_price = Some(50_000.0);
        strategy.position_size = 0.004;
        strategy.base_price = Some(50_000.0);
        strategy.state = State::PlaceSo;
        strategy.allow_cycle = false;
        strategy.was_in_position = true;

        // Симулируем аккаунт с открытой позицией
        let mut account = Account::new(10_000.0);
        account.positions.insert(
            "BTCUSDT".into(),
            crate::types::Position {
                symbol: "BTCUSDT".into(),
                side: Side::Buy,
                size: 0.004,
                avg_entry_price: 50_000.0,
                unrealized_pnl: 0.0,
                realized_pnl: 0.0,
                initial_margin: 0.0,
            },
        );

        let actions = strategy.on_candle(&make_mp(50_000.0, 1), &account);

        let so_orders: Vec<_> = actions
            .iter()
            .filter_map(|a| match a {
                StrategyAction::PlaceOrder(o) if o.label.as_deref().unwrap_or("").starts_with("SO") => {
                    Some(o.label.as_deref().unwrap())
                }
                _ => None,
            })
            .collect();

        assert_eq!(so_orders, vec!["SO1"], "должен выставиться только SO1");
        assert!(strategy.grid[0].sent);
        assert!(!strategy.grid[1].sent);
        assert!(!strategy.grid[2].sent);
        assert_eq!(strategy.state, State::Active);

        let has_tp = actions.iter().any(|a| {
            matches!(a, StrategyAction::PlaceOrder(o) if o.label.as_deref().unwrap_or("").starts_with("TP"))
        });
        assert!(has_tp, "после BO/SO1 должен появиться TP");
    }

    /// После fill SO1 выставляется SO2 и переставляется TP.
    #[test]
    fn test_so_fill_places_next_and_replaces_tp() {
        let mut strategy = GridBotStrategy::new(default_config());
        strategy.build_grid(50_000.0, 10_000.0);
        strategy.avg_entry_price = Some(50_000.0);
        strategy.position_size = 0.004;
        strategy.state = State::Active;

        // «Выставляем» SO1
        let so1_id = Uuid::new_v4();
        strategy.grid[0].sent = true;
        strategy.grid[0].order_id = Some(so1_id);
        strategy.tp_order_id = Some(Uuid::new_v4());

        let fill = Fill {
            order_id: so1_id,
            symbol: "BTCUSDT".into(),
            side: Side::Buy,
            fill_price: 49_500.0,
            quantity: strategy.grid[0].quantity,
            commission: 0.0,
            filled_at: 1,
            label: Some("SO1".into()),
        };

        let actions = strategy.on_fill(&fill, &Account::new(10_000.0));

        assert!(strategy.grid[0].filled);
        assert!(strategy.grid[1].sent, "после SO1 должен выставиться SO2");
        assert!(!strategy.grid[2].sent, "SO3 ещё не должен быть выставлен");

        let labels: Vec<_> = actions
            .iter()
            .filter_map(|a| match a {
                StrategyAction::PlaceOrder(o) => o.label.as_deref(),
                _ => None,
            })
            .collect();

        assert!(labels.iter().any(|l| *l == "SO2"), "ожидался PlaceOrder SO2: {:?}", labels);
        assert!(
            labels.iter().any(|l| l.starts_with("TP")),
            "ожидался новый TP после SO: {:?}",
            labels
        );
        assert!(
            actions.iter().any(|a| matches!(a, StrategyAction::CancelOrder(_))),
            "старый TP должен быть отменён"
        );
    }

    /// В Active без tp_needs_update TP не переставляется на каждой свече.
    #[test]
    fn test_tp_not_replaced_every_candle() {
        let mut strategy = GridBotStrategy::new(default_config());
        strategy.build_grid(50_000.0, 10_000.0);
        strategy.avg_entry_price = Some(50_000.0);
        strategy.position_size = 0.004;
        strategy.state = State::Active;
        strategy.was_in_position = true;
        strategy.tp_needs_update = false;
        strategy.tp_order_id = Some(Uuid::new_v4());
        strategy.grid[0].sent = true;

        let mut account = Account::new(10_000.0);
        account.positions.insert(
            "BTCUSDT".into(),
            crate::types::Position {
                symbol: "BTCUSDT".into(),
                side: Side::Buy,
                size: 0.004,
                avg_entry_price: 50_000.0,
                unrealized_pnl: 0.0,
                realized_pnl: 0.0,
                initial_margin: 0.0,
            },
        );

        let actions = strategy.on_candle(&make_mp(50_100.0, 2), &account);
        assert!(
            actions.is_empty(),
            "без изменения средней TP не должен переставляться: {:?}",
            actions
        );
    }
}
