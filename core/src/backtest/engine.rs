//! # engine.rs — главный event-loop бэктеста
//!
//! Связывает DataFeed → Strategy → ExecutionSimulator → PortfolioManager.
//! Один проход = один прогон бэктеста.
//!
//! ## Порядок обработки каждой свечи
//! 1. DataFeed.next() → MarketPrice
//! 2. Funding rate (каждые 480 свечей) — **до** проверки ликвидации
//! 3. PricePathResolver → ExecutionSimulator → Fill (с проверкой ликвидации на каждом price event)
//! 4. Strategy.on_candle() → StrategyAction → dispatch → match лимитов
//! 5. PortfolioManager.on_candle() → EquityPoint (финальная проверка ликвидации)

use crate::data::DataFeed;
use crate::event_store::{Event, EventStore};
use crate::execution::ExecutionSimulator;
use crate::portfolio::{FundingSchedule, LiquidationCheckMode, PortfolioManager};
use crate::price_path::{OhlcPriceModel, PriceEvent, PricePathMode, PricePathResolver};
use crate::strategy::base::{Strategy, StrategyAction};
use crate::backtest::run_options::BacktestRunOptions;
use crate::types::{Account, Candle, EquityPoint, Fill, MarketPrice, TradeMarker};

/// Промежуточное состояние после прогона (до расчёта метрик)
pub struct RunState {
    pub equity_curve: Vec<EquityPoint>,
    pub fills: Vec<Fill>,
    pub trade_markers: Vec<TradeMarker>,
    pub final_account: Account,
    /// Сколько исполнений пропущено из-за нехватки баланса
    pub skipped_fills: u64,
    /// Дневные доходности (metrics_only)
    pub light_daily_returns: Vec<f64>,
    /// Максимальная просадка за прогон (metrics_only)
    pub light_max_drawdown_pct: f64,
    /// Максимальная длительность просадки (peak → восстановление), мс
    pub light_max_dd_duration_ms: i64,
    /// Финальная equity (metrics_only)
    pub light_final_equity: f64,
    pub metrics_only: bool,
    /// Прогон прерван из-за превышения max_drawdown_limit
    pub aborted_by_drawdown: bool,
    /// Счёт ликвидирован в ходе прогона
    pub liquidated: bool,
    /// Суммарный фандинг за прогон (отрицательный = уплачено)
    pub total_funding: f64,
}

pub struct BacktestEngine {
    pub feed: DataFeed,
    pub portfolio: PortfolioManager,
    pub execution: ExecutionSimulator,
    pub strategy: Box<dyn Strategy>,
    /// Журнал событий прогона (Этап 2). None = запись отключена.
    pub event_store: Option<EventStore>,
    /// Модель внутрисвечного пути цены (Этап 2).
    pub price_path: Box<dyn PricePathResolver>,
    /// Funding rate (Этап 2). None = отключено.
    pub funding: Option<FundingSchedule>,
    /// Закрытые свечи до начала периода — для прогрева индикаторов стратегии.
    pub warmup: Vec<MarketPrice>,
}

impl BacktestEngine {
    pub fn new(
        feed: DataFeed,
        portfolio: PortfolioManager,
        execution: ExecutionSimulator,
        strategy: Box<dyn Strategy>,
    ) -> Self {
        BacktestEngine {
            feed,
            portfolio,
            execution,
            strategy,
            event_store: None,
            price_path: Box::new(OhlcPriceModel::new(PricePathMode::Deterministic)),
            funding: None,
            warmup: Vec::new(),
        }
    }

    /// Свечи до начала периода (по возрастанию времени). Все, кроме последней,
    /// только прогревают индикаторы; на последней стратегия вызывается как на
    /// обычном закрытии свечи, и её ордера начинают работать с первой свечи
    /// периода — как в TradingView.
    pub fn with_warmup(mut self, candles: Vec<MarketPrice>) -> Self {
        self.warmup = candles;
        self
    }

    fn run_warmup(&mut self) {
        let warm = std::mem::take(&mut self.warmup);
        if let Some((last, rest)) = warm.split_last() {
            for mp in rest {
                self.strategy.warmup_candle(mp);
            }
            let actions = self.strategy.on_candle(last, &self.portfolio.account);
            self.dispatch_actions(actions);
        }
    }

    /// Включить funding rate из файла данных.
    pub fn with_funding(mut self, schedule: FundingSchedule) -> Self {
        self.funding = Some(schedule);
        self
    }

    /// Задать модель внутрисвечного пути цены.
    pub fn with_price_path(mut self, resolver: Box<dyn PricePathResolver>) -> Self {
        self.price_path = resolver;
        self
    }

    /// Включить запись событий прогона в EventStore.
    pub fn with_event_store(mut self, store: EventStore) -> Self {
        self.event_store = Some(store);
        self
    }

    /// Запустить прогон до конца данных (полный режим).
    pub fn run(&mut self) -> RunState {
        self.run_with_options(BacktestRunOptions::full())
    }

    /// Запустить прогон с заданными опциями (metrics-only, early abort по DD).
    pub fn run_with_options(&mut self, opts: BacktestRunOptions) -> RunState {
        let collect_markers = !opts.metrics_only;
        let liq_mode = LiquidationCheckMode::Fast;
        self.portfolio.set_liquidation_mode(liq_mode);
        let mut equity_curve: Vec<EquityPoint> = Vec::new();
        let mut all_fills: Vec<Fill> = Vec::new();
        let mut trade_markers: Vec<TradeMarker> = Vec::new();
        let mut skipped_fills: u64 = 0;
        let mut candle_count: u64 = 0;
        let mut light_daily_returns: Vec<f64> = Vec::new();
        let mut light_max_drawdown_pct: f64 = 0.0;
        let mut day_start_equity: f64 = self.portfolio.account.balance;
        let mut light_final_equity: f64 = self.portfolio.account.balance;
        // Трекинг max DDD (peak-to-recovery): O(1) на свечу, общий для обоих режимов.
        let mut light_peak_equity: f64 = self.portfolio.account.balance;
        let mut light_dd_start_ms: i64 = 0;
        let mut light_max_dd_duration_ms: i64 = 0;
        let mut aborted_by_drawdown = false;
        let mut liquidated = false;
        let mut total_funding: f64 = 0.0;

        // Диагностика производительности (временно): накопительные замеры
        // фаз внутри одной свечи, чтобы понять, где тратится время прогона.
        let t0 = std::time::Instant::now();
        self.run_warmup();
        let mut d_resolve = std::time::Duration::ZERO;
        let mut d_match1 = std::time::Duration::ZERO;
        let mut d_strategy = std::time::Duration::ZERO;
        let mut d_match2 = std::time::Duration::ZERO;
        let mut d_fills = std::time::Duration::ZERO;
        let mut d_equity = std::time::Duration::ZERO;
        let mut d_liq = std::time::Duration::ZERO;

        while let Some(mp) = self.feed.next() {
            candle_count += 1;

            if candle_count % 480 == 0 {
                if let Some(funding) = &self.funding {
                    let delta = funding.apply_funding(&mut self.portfolio, &mp);
                    if delta.abs() > 1e-12 {
                        total_funding += delta;
                        self.portfolio.invalidate_margin_cache();
                    }
                }
            }

            if self.portfolio.is_liquidated() {
                liquidated = true;
                let equity_point = self.portfolio.liquidated_equity_point(mp.timestamp);
                self.record_equity_point(
                    &mp,
                    &equity_point,
                    opts.metrics_only,
                    &mut equity_curve,
                    &mut light_final_equity,
                    &mut light_max_drawdown_pct,
                    candle_count,
                    &mut light_daily_returns,
                    &mut day_start_equity,
                    &mut light_peak_equity,
                    &mut light_dd_start_ms,
                    &mut light_max_dd_duration_ms,
                );
                break;
            }

            {
                let ts = std::time::Instant::now();
                let hit = self.check_liquidation_at_mark(
                    &mp,
                    mp.candle.open,
                    &mut all_fills,
                    &mut trade_markers,
                    collect_markers,
                );
                d_liq += ts.elapsed();
                if hit {
                    liquidated = true;
                    let equity_point = self.portfolio.liquidated_equity_point(mp.timestamp);
                    self.record_equity_point(
                        &mp,
                        &equity_point,
                        opts.metrics_only,
                        &mut equity_curve,
                        &mut light_final_equity,
                        &mut light_max_drawdown_pct,
                        candle_count,
                        &mut light_daily_returns,
                        &mut day_start_equity,
                        &mut light_peak_equity,
                        &mut light_dd_start_ms,
                        &mut light_max_dd_duration_ms,
                    );
                    break;
                }
            }

            // лимиты, висящие к открытию этой свечи (для исполнения по цене открытия)
            self.execution.begin_candle();

            let price_events = {
                let ts = std::time::Instant::now();
                let pe = self.price_path.resolve(&mp.candle);
                d_resolve += ts.elapsed();
                pe
            };
            // coarse_liquidation (UI+optimizer): не проверяем liq на каждом PriceEvent.
            // Факт ликвидации ловится на open (выше) и adverse extreme (ниже).
            let mut halted = false;
            for pe in &price_events {
                let ts = std::time::Instant::now();
                let mut event_fills = self.execution.process_price_event(pe, &mp.candle);
                d_match1 += ts.elapsed();
                if !event_fills.is_empty() {
                    let ts = std::time::Instant::now();
                    self.process_fills(
                        &mp.candle,
                        &mut event_fills,
                        &mut all_fills,
                        &mut trade_markers,
                        &mut skipped_fills,
                        collect_markers,
                        &price_events,
                    );
                    d_fills += ts.elapsed();
                }

                if !opts.coarse_liquidation {
                    let ts = std::time::Instant::now();
                    let hit = self.check_liquidation_at_mark(
                        &mp,
                        pe.price,
                        &mut all_fills,
                        &mut trade_markers,
                        collect_markers,
                    );
                    d_liq += ts.elapsed();
                    if hit {
                        liquidated = true;
                        halted = true;
                        tracing::warn!(
                            "Ликвидация UTA: symbol={} mark={:.4} candle={}",
                            mp.symbol,
                            pe.price,
                            candle_count
                        );
                        break;
                    }
                }
            }

            if halted {
                let equity_point = self.portfolio.liquidated_equity_point(mp.timestamp);
                self.record_equity_point(
                    &mp,
                    &equity_point,
                    opts.metrics_only,
                    &mut equity_curve,
                    &mut light_final_equity,
                    &mut light_max_drawdown_pct,
                    candle_count,
                    &mut light_daily_returns,
                    &mut day_start_equity,
                    &mut light_peak_equity,
                    &mut light_dd_start_ms,
                    &mut light_max_dd_duration_ms,
                );
                break;
            }

            let candle_actions = {
                let ts = std::time::Instant::now();
                let a = self.strategy.on_candle(&mp, &self.portfolio.account);
                d_strategy += ts.elapsed();
                a
            };
            let needs_rematch = candle_actions.iter().any(|a| {
                matches!(
                    a,
                    StrategyAction::PlaceOrder(_) | StrategyAction::ModifyOrder { .. }
                )
            });
            self.dispatch_actions(candle_actions);

            // Ордера, поставленные стратегией в этой свече, матчим через PricePath повторно.
            // Пропускаем Open-событие (индекс 0) — оно уже обработано в первом цикле,
            // и повторное исполнение маркет-ордеров недопустимо. process_price_event на
            // не-Open событиях работает только с лимитами, что нам и нужно.
            //
            // Если on_candle не поставил/не изменил ордера — повторный проход бессмысленен:
            // все pending уже прошли match1 на тех же price_events.
            if needs_rematch && self.strategy.same_candle_rematch()
                && self.execution.has_pending_limits()
            {
                for pe in price_events.iter().skip(1) {
                    let ts = std::time::Instant::now();
                    let mut event_fills = self.execution.process_price_event(pe, &mp.candle);
                    d_match2 += ts.elapsed();
                    if !event_fills.is_empty() {
                        let ts = std::time::Instant::now();
                        self.process_fills(
                            &mp.candle,
                            &mut event_fills,
                            &mut all_fills,
                            &mut trade_markers,
                            &mut skipped_fills,
                            collect_markers,
                            &price_events[1..],
                        );
                        d_fills += ts.elapsed();
                    }

                    if !opts.coarse_liquidation {
                        let ts = std::time::Instant::now();
                        let hit = self.check_liquidation_at_mark(
                            &mp,
                            pe.price,
                            &mut all_fills,
                            &mut trade_markers,
                            collect_markers,
                        );
                        d_liq += ts.elapsed();
                        if hit {
                            liquidated = true;
                            break;
                        }
                    }
                }
            }

            {
                let ts = std::time::Instant::now();
                let hit = self.check_liquidation_from_candle(
                    &mp,
                    &mut all_fills,
                    &mut trade_markers,
                    collect_markers,
                );
                d_liq += ts.elapsed();
                if hit {
                    liquidated = true;
                    let equity_point = self.portfolio.liquidated_equity_point(mp.timestamp);
                    self.record_equity_point(
                        &mp,
                        &equity_point,
                        opts.metrics_only,
                        &mut equity_curve,
                        &mut light_final_equity,
                        &mut light_max_drawdown_pct,
                        candle_count,
                        &mut light_daily_returns,
                        &mut day_start_equity,
                        &mut light_peak_equity,
                        &mut light_dd_start_ms,
                        &mut light_max_dd_duration_ms,
                    );
                    break;
                }
            }

            let equity_point = self.portfolio.on_candle(&mp);
            if self.portfolio.is_liquidated() {
                liquidated = true;
                self.execution.cancel_all();
                self.record_liquidation_fill(
                    &mut all_fills,
                    &mut trade_markers,
                    collect_markers,
                );
            }
            {
                let ts = std::time::Instant::now();
                self.record_equity_point(
                    &mp,
                    &equity_point,
                    opts.metrics_only,
                    &mut equity_curve,
                    &mut light_final_equity,
                    &mut light_max_drawdown_pct,
                    candle_count,
                    &mut light_daily_returns,
                    &mut day_start_equity,
                    &mut light_peak_equity,
                    &mut light_dd_start_ms,
                    &mut light_max_dd_duration_ms,
                );
                d_equity += ts.elapsed();
            }

            if liquidated {
                break;
            }

            if candle_count % 10_000 == 0 && !opts.metrics_only {
                self.append_portfolio_snapshot(&mp, &equity_point);
            }

            if let Some(limit) = opts.max_drawdown_limit {
                if equity_point.drawdown_pct > limit {
                    aborted_by_drawdown = true;
                    break;
                }
            }
        }

        let finish_actions = self.strategy.on_finish(&self.portfolio.account);
        self.dispatch_actions(finish_actions);

        if skipped_fills > 0 {
            tracing::debug!(
                "Пропущено исполнений из-за нехватки баланса: {}",
                skipped_fills
            );
        }

        // Диагностика производительности: доли времени по фазам прогона.
        let total = t0.elapsed();
        let ms = |d: std::time::Duration| (d.as_secs_f64() * 1000.0) as u64;
        tracing::info!(
            "ПРОФИЛЬ ПРОГОНА: свечей={} | всего={:.1}с | resolve={}мс | match1={}мс | strategy(on_candle)={}мс | match2={}мс | fills={}мс | liq={}мс | equity={}мс",
            candle_count,
            total.as_secs_f64(),
            ms(d_resolve),
            ms(d_match1),
            ms(d_strategy),
            ms(d_match2),
            ms(d_fills),
            ms(d_liq),
            ms(d_equity),
        );

        RunState {
            equity_curve,
            fills: all_fills,
            trade_markers,
            final_account: self.portfolio.account.clone(),
            skipped_fills,
            light_daily_returns,
            light_max_drawdown_pct,
            light_max_dd_duration_ms,
            light_final_equity,
            metrics_only: opts.metrics_only,
            aborted_by_drawdown,
            liquidated,
            total_funding,
        }
    }

    /// Проверить ликвидацию по цене; при срабатывании отменить все ордера.
    fn check_liquidation_at_mark(
        &mut self,
        mp: &MarketPrice,
        mark: f64,
        all_fills: &mut Vec<Fill>,
        trade_markers: &mut Vec<TradeMarker>,
        collect_markers: bool,
    ) -> bool {
        if !self.portfolio.has_open_position(&mp.symbol) {
            return false;
        }
        if self.portfolio.try_liquidate_at_mark(mp, mark) {
            self.execution.cancel_all();
            self.record_liquidation_fill(all_fills, trade_markers, collect_markers);
            true
        } else {
            false
        }
    }

    /// Финальная проверка ликвидации по экстремумам свечи (после лимитных ордеров).
    fn check_liquidation_from_candle(
        &mut self,
        mp: &MarketPrice,
        all_fills: &mut Vec<Fill>,
        trade_markers: &mut Vec<TradeMarker>,
        collect_markers: bool,
    ) -> bool {
        if self.portfolio.is_liquidated() {
            self.execution.cancel_all();
            return true;
        }
        let pos = match self.portfolio.account.positions.get(&mp.symbol) {
            Some(pos) if !pos.is_empty() => pos.side,
            _ => return false,
        };
        let adverse_prices = match pos {
            crate::types::Side::Buy => [mp.candle.low, mp.candle.close],
            crate::types::Side::Sell => [mp.candle.high, mp.candle.close],
        };
        for &price in &adverse_prices {
            if self.check_liquidation_at_mark(
                mp,
                price,
                all_fills,
                trade_markers,
                collect_markers,
            ) {
                return true;
            }
        }
        false
    }

    /// Записать синтетический Fill ликвидации в историю прогона.
    fn record_liquidation_fill(
        &mut self,
        all_fills: &mut Vec<Fill>,
        trade_markers: &mut Vec<TradeMarker>,
        collect_markers: bool,
    ) {
        if let Some(mut fill) = self.portfolio.take_liquidation_fill() {
            fill.commission = self.execution.fee_for(fill.fill_price, fill.quantity);
            if collect_markers {
                trade_markers.push(TradeMarker {
                    timestamp: fill.filled_at,
                    price: fill.fill_price,
                    side: fill.side,
                    quantity: fill.quantity,
                    label: fill.label.clone(),
                });
            }
            all_fills.push(fill);
        }
    }

    /// Записать точку эквити и обновить metrics-only агрегаты.
    fn record_equity_point(
        &self,
        mp: &MarketPrice,
        equity_point: &EquityPoint,
        metrics_only: bool,
        equity_curve: &mut Vec<EquityPoint>,
        light_final_equity: &mut f64,
        light_max_drawdown_pct: &mut f64,
        candle_count: u64,
        light_daily_returns: &mut Vec<f64>,
        day_start_equity: &mut f64,
        light_peak_equity: &mut f64,
        light_dd_start_ms: &mut i64,
        light_max_dd_duration_ms: &mut i64,
    ) {
        *light_final_equity = equity_point.equity;
        *light_max_drawdown_pct = light_max_drawdown_pct.max(equity_point.drawdown_pct);

        if metrics_only {
            if candle_count % 1440 == 1 {
                *day_start_equity = equity_point.equity;
            }
            if candle_count % 1440 == 0 && *day_start_equity > 0.0 {
                light_daily_returns
                    .push((equity_point.equity - *day_start_equity) / *day_start_equity);
            }
        } else {
            equity_curve.push(equity_point.clone());
        }

        // Max DDD: peak-to-recovery (общий для обоих режимов, O(1) на свечу).
        if equity_point.equity >= *light_peak_equity {
            if *light_dd_start_ms != 0 {
                let dur = equity_point.timestamp - *light_dd_start_ms;
                if dur > *light_max_dd_duration_ms {
                    *light_max_dd_duration_ms = dur;
                }
            }
            *light_peak_equity = equity_point.equity;
            *light_dd_start_ms = 0;
        } else if *light_dd_start_ms == 0 {
            *light_dd_start_ms = equity_point.timestamp;
        }
        // Незавершённая просадка (на конец прогона) тоже считается: её длина
        // только растёт, поэтому максимум на каждой свече даёт верный итог.
        if *light_dd_start_ms != 0 {
            let ongoing = equity_point.timestamp - *light_dd_start_ms;
            if ongoing > *light_max_dd_duration_ms {
                *light_max_dd_duration_ms = ongoing;
            }
        }

        let _ = mp;
    }

    /// Обработать очередь Fill: apply → on_fill → dispatch → новые лимиты на этой свече.
    /// Каскадные ордера матчятся через PricePath (price_events), а не по диапазону [Low,High].
    fn process_fills(
        &mut self,
        candle: &Candle,
        queue: &mut Vec<Fill>,
        all_fills: &mut Vec<Fill>,
        trade_markers: &mut Vec<TradeMarker>,
        skipped_fills: &mut u64,
        collect_markers: bool,
        price_events: &[PriceEvent],
    ) {
        if self.portfolio.is_liquidated() {
            queue.clear();
            return;
        }

        let mut idx = 0;
        while idx < queue.len() {
            let mut fill = queue[idx].clone();
            idx += 1;

            if fill.label.as_deref() == Some("TPL") {
                if let Some(pos) = self.portfolio.account.positions.get(&fill.symbol) {
                    if !pos.is_empty() && pos.size > fill.quantity {
                        fill.quantity = pos.size;
                        fill.commission = self.execution.fee_for(fill.fill_price, fill.quantity);
                    }
                }
            }

            if !self.portfolio.can_apply_fill(&fill) {
                *skipped_fills += 1;
                continue;
            }

            if let Err(e) = self.portfolio.apply_fill(&fill) {
                *skipped_fills += 1;
                tracing::debug!("Fill пропущен: {e}");
                continue;
            }

            all_fills.push(fill.clone());
            if collect_markers {
                trade_markers.push(TradeMarker {
                    timestamp: fill.filled_at,
                    price: fill.fill_price,
                    side: fill.side,
                    quantity: fill.quantity,
                    label: fill.label.clone(),
                });
            }

            self.append_order_filled(&fill, candle);

            let actions = self.strategy.on_fill(&fill, &self.portfolio.account);
            let placed_new = actions.iter().any(|a| {
                matches!(a, StrategyAction::PlaceOrder(_) | StrategyAction::ModifyOrder { .. })
            });
            self.dispatch_actions(actions);

            // Каскадные ордера матчим через PricePath, а не по диапазону [Low,High].
            // Если on_fill ничего не поставил/не изменил — повторный проход пути
            // по уже проверенным pending бессмысленен.
            if placed_new && self.execution.has_pending_limits() {
                for pe in price_events.iter() {
                    queue.extend(self.execution.process_price_event(pe, candle));
                }
            }
        }
    }

    /// Записать OrderFilled в EventStore (если включён).
    fn append_order_filled(&mut self, fill: &Fill, candle: &Candle) {
        if let Some(store) = &mut self.event_store {
            let equity_after = self
                .portfolio
                .account
                .equity_at_price(&fill.symbol, candle.close);
            let _ = store.append(Event::OrderFilled {
                timestamp: fill.filled_at,
                fill: fill.clone(),
                balance_after: self.portfolio.account.balance,
                equity_after,
            });
        }
    }

    /// Записать PortfolioSnapshot в EventStore (если включён).
    fn append_portfolio_snapshot(&mut self, mp: &MarketPrice, equity_point: &EquityPoint) {
        if let Some(store) = &mut self.event_store {
            let pos = self.portfolio.account.positions.get(&mp.symbol);
            let (position_size, avg_entry_price, unrealized_pnl) = pos
                .map(|p| (p.size, p.avg_entry_price, p.unrealized_pnl))
                .unwrap_or((0.0, 0.0, 0.0));

            let _ = store.append(Event::PortfolioSnapshot {
                timestamp: mp.timestamp,
                balance: self.portfolio.account.balance,
                equity: equity_point.equity,
                position_size,
                avg_entry_price,
                unrealized_pnl,
                drawdown_pct: equity_point.drawdown_pct,
            });
        }
    }

    /// Диспетчер действий стратегии → ExecutionSimulator
    fn dispatch_actions(&mut self, actions: Vec<StrategyAction>) {
        if self.portfolio.is_liquidated() {
            return;
        }

        for action in actions {
            match action {
                StrategyAction::PlaceOrder(order) => {
                    self.execution.place_order(order);
                }
                StrategyAction::ModifyOrder { id, price, quantity } => {
                    self.execution.modify_order(id, price, quantity);
                }
                StrategyAction::CancelOrder(id) => {
                    self.execution.cancel_order(id);
                }
            }
        }
    }
}

#[cfg(test)]
mod engine_liquidation_tests {
    use super::*;
    use std::sync::Arc;

    use crate::data::{ArrowStore, DataFeed};
    use crate::execution::ExecutionSimulator;
    use crate::portfolio::PortfolioManager;
    use crate::price_path::{OhlcPriceModel, PricePathMode};
    use crate::strategy::base::{Strategy, StrategyAction};
    use crate::types::{Account, Fill, MarketPrice, Side};
    use uuid::Uuid;

    struct IdleStrategy;

    impl Strategy for IdleStrategy {
        fn name(&self) -> &str {
            "idle"
        }

        fn on_candle(&mut self, _: &MarketPrice, _: &Account) -> Vec<StrategyAction> {
            vec![]
        }
    }

    fn crash_candles() -> Vec<Candle> {
        let stable: Vec<Candle> = (0..3)
            .map(|i| Candle {
                symbol: "BTCUSDT".into(),
                open_time: i * 60_000,
                open: 50.0,
                high: 50.5,
                low: 49.5,
                close: 50.0,
                volume: 1.0,
            })
            .collect();
        let crash = Candle {
            symbol: "BTCUSDT".into(),
            open_time: 3 * 60_000,
            open: 50.0,
            high: 50.5,
            low: 44.0,
            close: 45.0,
            volume: 1.0,
        };
        stable.into_iter().chain([crash]).collect()
    }

    #[test]
    fn engine_stops_backtest_on_liquidation() {
        let store = Arc::new(ArrowStore::new("BTCUSDT".into(), crash_candles()));
        let feed = DataFeed::from_arc(Arc::clone(&store), 0, 4 * 60_000);
        let mut portfolio = PortfolioManager::new(1_000.0, 10.0);
        portfolio
            .apply_fill(&Fill {
                order_id: Uuid::new_v4(),
                symbol: "BTCUSDT".into(),
                side: Side::Buy,
                fill_price: 50.0,
                quantity: 200.0,
                commission: 0.0,
                filled_at: 0,
                label: None,
            })
            .expect("open max long");

        let mut engine = BacktestEngine::new(
            feed,
            portfolio,
            ExecutionSimulator::new(0.0),
            Box::new(IdleStrategy),
        );
        engine.price_path = Box::new(OhlcPriceModel::new(PricePathMode::AlwaysLowFirst));

        let state = engine.run();
        assert!(state.liquidated);
        assert!((state.light_final_equity).abs() < 1e-10);
        assert_eq!(state.equity_curve.len(), 4);
        let last = state.equity_curve.last().expect("last equity");
        assert!((last.equity).abs() < 1e-10);
        assert!((last.drawdown_pct - 100.0).abs() < 0.01);
        assert!(engine.execution.active_order_count() == 0);
        let liq = state.fills.iter().find(|f| f.label.as_deref() == Some("liq"));
        assert!(liq.is_some(), "ожидался Fill ликвидации");
        let liq = liq.unwrap();
        assert_eq!(liq.side, Side::Sell);
        assert!(liq.quantity > 0.0);
        assert!(state.trade_markers.iter().any(|m| m.label.as_deref() == Some("liq")));
    }
}
