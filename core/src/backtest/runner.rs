//! # runner.rs — сборка компонентов и запуск прогона

use std::sync::Arc;

use crate::backtest::engine::BacktestEngine;
use crate::backtest::run_options::BacktestRunOptions;
use crate::data::{aggregate_candles, ArrowStore, DataFeed};
use crate::execution::ExecutionSimulator;
use crate::portfolio::{
    manager::PortfolioManager,
    pnl::{calculate_metrics, calculate_metrics_light},
    FundingSchedule,
};
use crate::price_path::StatisticalModel;
use crate::strategy::{
    base::Strategy,
    gridbot::GridBotStrategy,
    gridbot_filter::{GridBotFilterStrategy, PumpFilter, RsiFilter, RsiSource, SmaFilter},
};
use crate::types::{BacktestConfig, BacktestResult, Candle, MarketPrice, StrategyConfig, StrategyType};
use crate::types::Result;

/// Интервал свечей стора (по двум соседним свечам), мс. Для одной свечи — 60 000.
fn feed_interval_ms(store: &ArrowStore) -> i64 {
    let c = store.candles();
    if c.len() >= 2 {
        (c[1].open_time - c[0].open_time).max(60_000)
    } else {
        60_000
    }
}

/// Агрегировать сырой стор в заданный таймфрейм (в мс).
/// Интервалы <= 1m возвращают стор как есть.
pub fn aggregate_store(base: &Arc<ArrowStore>, interval_ms: i64) -> Arc<ArrowStore> {
    if interval_ms <= 60_000 {
        return Arc::clone(base);
    }
    let aggregated = aggregate_candles(base.candles(), interval_ms);
    Arc::new(ArrowStore::new(base.symbol.clone(), aggregated))
}

/// Прочитать процент Low-first для PricePath из `data/config.json` рядом с exe.
/// Поле: price_path_bull_low_first_pct. Нет файла/поля → 85.0 (default).
fn read_price_path_pct() -> f64 {
    let path = crate::paths::config_path();
    if !path.exists() {
        return 85.0;
    }
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return 85.0,
    };
    let json: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    json.get("price_path_bull_low_first_pct")
        .and_then(|v| v.as_f64())
        .filter(|&p| p > 0.0 && p < 100.0)
        .unwrap_or(85.0)
}

pub struct BacktestRunner {
    store: Arc<ArrowStore>,
}

impl BacktestRunner {
    pub fn new(store: ArrowStore) -> Self {
        BacktestRunner {
            store: Arc::new(store),
        }
    }

    /// Создать runner с общим хранилищем (для оптимизатора — без копирования свечей).
    pub fn with_shared_store(store: Arc<ArrowStore>) -> Self {
        BacktestRunner { store }
    }

    /// Полный прогон для UI.
    pub fn run(&self, config: &BacktestConfig) -> Result<BacktestResult> {
        self.run_with_options(config, BacktestRunOptions::full())
    }

    /// Запустить прогон с заданным режимом.
    pub fn run_with_options(
        &self,
        config: &BacktestConfig,
        opts: BacktestRunOptions,
    ) -> Result<BacktestResult> {
        let feed_store = if let Some(tf_ms) = config.grid_timeframe_ms {
            // GridBot-стратегии: опциональная агрегация в заданный ТФ.
            // Пустой/нулевой ТФ = сырой M1 (поведение по умолчанию).
            aggregate_store(&self.store, tf_ms)
        } else {
            Arc::clone(&self.store)
        };

        let feed = DataFeed::from_arc(
            Arc::clone(&feed_store),
            config.start_time,
            config.end_time,
        );

        let strategy: Box<dyn Strategy> = match config.strategy_type {
            StrategyType::GridBotOriginal => {
                let StrategyConfig::GridBot(gb_config) = &config.strategy;
                Box::new(GridBotStrategy::new(gb_config.clone()))
            }
            StrategyType::GridBotWithFilters => {
                let StrategyConfig::GridBot(gb_config) = &config.strategy;
                let rsi = RsiFilter {
                    enabled: config.rsi_filter.enabled,
                    length: config.rsi_filter.length,
                    source: match config.rsi_filter.source {
                        crate::types::RsiSource::Close => RsiSource::Close,
                        crate::types::RsiSource::Ohlc4 => RsiSource::Ohlc4,
                    },
                    long_threshold: config.rsi_filter.long_threshold,
                    short_threshold: config.rsi_filter.short_threshold,
                };
                let pump = PumpFilter {
                    enabled: config.pump_filter.enabled,
                    pump_window_hours: config.pump_filter.pump_window_hours,
                    pump_threshold_pct: config.pump_filter.pump_threshold_pct,
                    pause_hours: config.pump_filter.pause_hours,
                };
                let sma = SmaFilter {
                    enabled: config.sma_filter.enabled,
                    length: config.sma_filter.length,
                    shift_pct: config.sma_filter.shift_pct,
                };
                Box::new(GridBotFilterStrategy::new(gb_config.clone(), rsi, pump, sma))
            }
        };

        let portfolio = PortfolioManager::with_symbol(
            config.initial_balance,
            config.leverage,
            &config.symbol,
        );
        let execution = ExecutionSimulator::new(config.commission_pct);
        let pct = read_price_path_pct();
        let price_resolver: Box<dyn crate::price_path::PricePathResolver> =
            Box::new(StatisticalModel::new(pct));
        // Прогрев: последние закрытые свечи до начала периода (если они есть
        // в сторе и стратегия просит). Свеча, внутри которой начинается период,
        // в прогрев не идёт.
        let need = strategy.warmup_bars();
        let warmup: Vec<MarketPrice> = if need > 0 {
            let interval = feed_interval_ms(&feed_store);
            let pre: Vec<&Candle> = feed_store
                .candles()
                .iter()
                .filter(|c| c.open_time + interval <= config.start_time)
                .collect();
            pre[pre.len().saturating_sub(need)..]
                .iter()
                .map(|c| MarketPrice {
                    symbol: config.symbol.clone(),
                    timestamp: c.open_time,
                    candle: (*c).clone(),
                })
                .collect()
        } else {
            Vec::new()
        };
        let mut engine = BacktestEngine::new(feed, portfolio, execution, strategy)
            .with_price_path(price_resolver)
            .with_warmup(warmup);

        // Подключить funding rate, если есть файл data/funding/{symbol}.parquet.
        // FundingSchedule::load сама возвращает пустое расписание при отсутствии файла,
        // поэтому ошибки быть не должно. Но на всякий случай логируем сбой и идём дальше
        // (funding — уточнение, а не критичный для прогона компонент).
        match FundingSchedule::load_for_exchange(config.exchange, &config.symbol) {
            Ok(schedule) => {
                engine = engine.with_funding(schedule);
            }
            Err(e) => {
                tracing::warn!("FundingSchedule не загружен для {}: {}", config.symbol, e);
            }
        }

        tracing::debug!(
            "Прогон: {} [{} .. {}] metrics_only={}",
            config.symbol,
            config.start_time,
            config.end_time,
            opts.metrics_only,
        );

        let run_state = engine.run_with_options(opts);

        let metrics = if run_state.metrics_only {
            calculate_metrics_light(
                &run_state.fills,
                config.initial_balance,
                run_state.light_final_equity,
                run_state.light_max_drawdown_pct,
                run_state.light_max_dd_duration_ms,
                &run_state.light_daily_returns,
                config.start_time,
                config.end_time,
                run_state.total_funding,
            )
        } else {
            calculate_metrics(
                &run_state.equity_curve,
                &run_state.fills,
                config.initial_balance,
                config.start_time,
                config.end_time,
                run_state.total_funding,
            )
        };

        Ok(BacktestResult {
            metrics,
            equity_curve: run_state.equity_curve,
            trade_markers: run_state.trade_markers,
            fills: run_state.fills,
            aborted_by_drawdown: run_state.aborted_by_drawdown,
            liquidated: run_state.liquidated,
            debug_data_source: String::new(),
            debug_store_candles: 0,
            debug_range_candles: 0,
            monthly_returns: Vec::new(),
        })
    }
}
