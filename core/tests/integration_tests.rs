//! # integration_tests.rs — сквозные тесты бэктеста
//!
//! Проверяют полный цикл: данные → стратегия → результат.
//! Не мокают отдельные модули — тестируют систему целиком.
//!
//! Запуск: `cd core && cargo test integration`

use backtester_core::{
    backtest::runner::BacktestRunner,
    data::{ArrowStore, ParquetLoader},
    types::{BacktestConfig, BacktestResult, Candle, GridBotConfig, GridDirection, StrategyConfig},
};

// ─── Вспомогательные функции ─────────────────────────────────────────────────

/// Создать синтетические свечи: цена колеблется вокруг base_price
fn make_candles(count: usize, base_price: f64, symbol: &str) -> Vec<Candle> {
    (0..count)
        .map(|i| {
            let phase = (i as f64 * 0.05).sin();
            let price = base_price + phase * base_price * 0.02;

            Candle {
                symbol: symbol.to_string(),
                open_time: (i as i64) * 60_000,
                open: price,
                high: price * 1.005,
                low: price * 0.995,
                close: price,
                volume: 10.0,
            }
        })
        .collect()
}

/// Восходящий тренд — стратегия чаще совершает сделки
fn make_uptrend_candles(count: usize, base_price: f64, symbol: &str) -> Vec<Candle> {
    (0..count)
        .map(|i| {
            let price = base_price + (i as f64) * 10.0;
            Candle {
                symbol: symbol.to_string(),
                open_time: (i as i64) * 60_000,
                open: price,
                high: price * 1.002,
                low: price * 0.998,
                close: price,
                volume: 10.0,
            }
        })
        .collect()
}

/// Конфиг по умолчанию для тестов
fn default_config(symbol: &str, candle_count: usize) -> BacktestConfig {
    BacktestConfig {
        exchange: Default::default(),
        symbol: symbol.to_string(),
        initial_balance: 1_000.0,
        commission_pct: 0.1,
        leverage: 10.0,
        start_time: 0,
        end_time: (candle_count as i64) * 60_000,
        strategy: StrategyConfig::GridBot(GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 5.0,
            take_profit_pct: 1.0,
            max_so: 3,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }),
        strategy_type: Default::default(),
        rsi_filter: Default::default(),
        pump_filter: Default::default(),
        sma_filter: Default::default(),
            grid_timeframe_ms: None,
    }
}

fn run_with_candles(candles: Vec<Candle>, config: &BacktestConfig) -> BacktestResult {
    let store = ArrowStore::new(config.symbol.clone(), candles);
    BacktestRunner::new(store)
        .run(config)
        .expect("бэктест должен завершиться без ошибок")
}

/// Проверить согласованность полного результата прогона
fn assert_full_result_invariants(result: &BacktestResult, config: &BacktestConfig, candle_count: usize) {
    assert_eq!(result.metrics.initial_balance, config.initial_balance);
    assert_eq!(result.metrics.start_time, config.start_time);
    assert_eq!(result.metrics.end_time, config.end_time);

    if result.liquidated {
        assert!((result.metrics.final_equity).abs() < 1e-10, "после ликвидации equity = 0");
        assert!(
            !result.equity_curve.is_empty(),
            "должна быть хотя бы одна точка equity до остановки"
        );
        assert!(
            result.equity_curve.len() <= candle_count,
            "прогон останавливается после ликвидации"
        );
        let last = result.equity_curve.last().expect("equity_curve");
        assert!((last.equity).abs() < 1e-10);
        assert!((last.drawdown_pct - 100.0).abs() < 0.01);
        return;
    }

    assert!(result.metrics.final_equity > 0.0, "equity должна быть положительной");
    assert_eq!(
        result.equity_curve.len(),
        candle_count,
        "на каждую свечу должна быть одна точка equity"
    );

    assert_eq!(
        result.trade_markers.len(),
        result.fills.len(),
        "число маркеров должно совпадать с числом fills"
    );

    for (marker, fill) in result.trade_markers.iter().zip(result.fills.iter()) {
        assert_eq!(marker.timestamp, fill.filled_at);
        assert_eq!(marker.price, fill.fill_price);
        assert_eq!(marker.side, fill.side);
        assert_eq!(marker.quantity, fill.quantity);
        assert_eq!(marker.label, fill.label);
    }

    for window in result.equity_curve.windows(2) {
        assert!(
            window[1].timestamp >= window[0].timestamp,
            "timestamps equity_curve должны быть неубывающими"
        );
    }

    for point in &result.equity_curve {
        assert!(
            point.drawdown_pct >= 0.0,
            "просадка не может быть отрицательной: {}",
            point.drawdown_pct
        );
    }

    assert!(
        result.metrics.win_rate_pct >= 0.0 && result.metrics.win_rate_pct <= 100.0,
        "win rate должен быть в диапазоне 0..100"
    );
}

// ─── Тесты ───────────────────────────────────────────────────────────────────

#[test]
fn integration_full_run_produces_result() {
    let symbol = "BTCUSDT";
    let candles = make_candles(500, 50_000.0, symbol);
    let config = default_config(symbol, 500);

    let result = run_with_candles(candles, &config);
    assert_full_result_invariants(&result, &config, 500);
}

#[test]
fn integration_full_pipeline_with_trades() {
    let symbol = "BTCUSDT";
    let candles = make_uptrend_candles(300, 50_000.0, symbol);
    let config = default_config(symbol, 300);

    let result = run_with_candles(candles, &config);
    assert_full_result_invariants(&result, &config, 300);

    assert!(
        result.metrics.total_trades > 0,
        "на восходящем тренде GridBot должен совершить хотя бы одну сделку"
    );
    assert!(
        result.metrics.total_commission > 0.0,
        "при наличии сделок комиссия должна быть > 0"
    );
    assert!(
        !result.fills.is_empty(),
        "список fills не должен быть пустым"
    );
}

#[test]
fn integration_equity_curve_monotonic_timestamps() {
    let symbol = "BTCUSDT";
    let candles = make_candles(200, 50_000.0, symbol);
    let config = default_config(symbol, 200);

    let result = run_with_candles(candles, &config);

    for window in result.equity_curve.windows(2) {
        assert!(window[1].timestamp >= window[0].timestamp);
    }
}

#[test]
fn integration_drawdown_never_negative() {
    let symbol = "BTCUSDT";
    let candles = make_candles(300, 50_000.0, symbol);
    let config = default_config(symbol, 300);

    let result = run_with_candles(candles, &config);

    for point in &result.equity_curve {
        assert!(point.drawdown_pct >= 0.0, "просадка: {}", point.drawdown_pct);
    }
}

#[test]
fn integration_commission_reduces_balance() {
    let symbol = "BTCUSDT";
    let candles = make_uptrend_candles(300, 50_000.0, symbol);
    let config = default_config(symbol, 300);
    let result = run_with_candles(candles, &config);

    if result.metrics.total_trades > 0 {
        assert!(result.metrics.total_commission > 0.0);
    }
}

#[test]
fn integration_no_trades_when_no_balance() {
    let symbol = "BTCUSDT";
    let candles = make_candles(100, 50_000.0, symbol);

    let config = BacktestConfig {
        exchange: Default::default(),
        symbol: symbol.to_string(),
        initial_balance: 1.0,
        commission_pct: 0.1,
        leverage: 10.0,
        start_time: 0,
        end_time: 100 * 60_000,
        strategy: StrategyConfig::GridBot(GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 5.0,
            take_profit_pct: 1.0,
            max_so: 3,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }),
        strategy_type: Default::default(),
        rsi_filter: Default::default(),
        pump_filter: Default::default(),
        sma_filter: Default::default(),
            grid_timeframe_ms: None,
    };

    let result = run_with_candles(candles, &config);
    assert!(result.metrics.final_equity >= 0.0);
}

#[test]
fn integration_short_direction() {
    let symbol = "BTCUSDT";
    let candles: Vec<Candle> = (0..300)
        .map(|i| {
            let price = 50_000.0 - (i as f64) * 5.0;
            Candle {
                symbol: symbol.to_string(),
                open_time: (i as i64) * 60_000,
                open: price,
                high: price * 1.001,
                low: price * 0.999,
                close: price,
                volume: 10.0,
            }
        })
        .collect();

    let config = BacktestConfig {
        exchange: Default::default(),
        symbol: symbol.to_string(),
        initial_balance: 1_000.0,
        commission_pct: 0.1,
        leverage: 10.0,
        start_time: 0,
        end_time: 300 * 60_000,
        strategy: StrategyConfig::GridBot(GridBotConfig {
            direction: GridDirection::Short,
            base_order_pct: 5.0,
            take_profit_pct: 1.0,
            max_so: 3,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }),
        strategy_type: Default::default(),
        rsi_filter: Default::default(),
        pump_filter: Default::default(),
        sma_filter: Default::default(),
            grid_timeframe_ms: None,
    };

    let result = run_with_candles(candles, &config);
    assert!(result.metrics.final_equity >= 0.0);
    assert_eq!(result.equity_curve.len(), 300);
}

/// Сквозной прогон на реальных Parquet-данных (если они есть локально).
/// Пропускается автоматически, если data/HYPEUSDT/ рядом с exe отсутствует.
#[test]
fn integration_real_hypeusdt_parquet() {
    let loader = ParquetLoader::new(ParquetLoader::default_path());
    if !loader.available_symbols().iter().any(|s| s == "HYPEUSDT") {
        eprintln!("SKIP integration_real_hypeusdt_parquet: нет данных HYPEUSDT");
        return;
    }

    // 2026-01-01 .. 2026-01-07 UTC (первая неделя скачанных данных)
    let start_time = 1_767_225_600_000;
    let end_time = 1_767_830_399_000;

    let store = loader
        .load("HYPEUSDT", start_time, end_time)
        .expect("загрузка HYPEUSDT parquet");
    let candle_count = store.len();

    let config = BacktestConfig {
        exchange: Default::default(),
        symbol: "HYPEUSDT".to_string(),
        initial_balance: 1_000.0,
        commission_pct: 0.1,
        leverage: 10.0,
        start_time,
        end_time,
        strategy: StrategyConfig::GridBot(GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 2.0,
            take_profit_pct: 1.0,
            max_so: 5,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }),
        strategy_type: Default::default(),
        rsi_filter: Default::default(),
        pump_filter: Default::default(),
        sma_filter: Default::default(),
            grid_timeframe_ms: None,
    };

    let result = BacktestRunner::new(store)
        .run(&config)
        .expect("бэктест на реальных данных");

    assert!(candle_count > 0, "должны быть загружены свечи");
    assert_full_result_invariants(&result, &config, candle_count);
    assert!(
        result.metrics.total_trades > 0,
        "на реальных данных HYPEUSDT должны быть сделки"
    );
}

/// Сравнение max DD: полный прогон vs metrics-only (диагностика оптимизатора).
#[test]
fn integration_hype_metrics_only_max_dd() {
    use backtester_core::backtest::run_options::BacktestRunOptions;

    let loader = ParquetLoader::new(ParquetLoader::default_path());
    if !loader.available_symbols().iter().any(|s| s == "HYPEUSDT") {
        eprintln!("SKIP integration_hype_metrics_only_max_dd: нет данных HYPEUSDT");
        return;
    }

    let start_time = 1_767_225_600_000; // 2026-01-01 UTC
    let end_time = 1_781_366_399_000; // 2026-06-20 end of day UTC approx

    let store = loader
        .load("HYPEUSDT", start_time, end_time)
        .expect("загрузка HYPEUSDT parquet");

    let config = BacktestConfig {
        exchange: Default::default(),
        symbol: "HYPEUSDT".to_string(),
        initial_balance: 1_000.0,
        commission_pct: 0.1,
        leverage: 10.0,
        start_time,
        end_time,
        strategy: StrategyConfig::GridBot(GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 2.0,
            take_profit_pct: 1.0,
            max_so: 20,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }),
        strategy_type: Default::default(),
        rsi_filter: Default::default(),
        pump_filter: Default::default(),
        sma_filter: Default::default(),
            grid_timeframe_ms: None,
    };

    let runner = BacktestRunner::new(store);
    let full = runner.run(&config).expect("full run");
    let light = runner
        .run_with_options(&config, BacktestRunOptions::optimizer(Some(90.0)))
        .expect("metrics-only run");

    eprintln!(
        "HYPE max_dd: full={:.2}%, light={:.2}%",
        full.metrics.max_drawdown_pct, light.metrics.max_drawdown_pct
    );

    assert!(
        light.metrics.max_drawdown_pct <= 90.0,
        "metrics-only max_dd не должен превышать 90% для типичного конфига"
    );
}

/// Оптимизатор с max_dd_limit=90 должен возвращать результаты на HYPEUSDT.
#[test]
fn integration_hype_optimizer_max_dd_filter() {
    use backtester_core::optimizer::parameter_space::{ParameterGrid, ParameterRange};
    use backtester_core::optimizer::runner::{OptimizerRunConfig, OptimizerRunner, DEFAULT_TOP_K_CACHE};
    use backtester_core::optimizer::OptimizationTarget;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    let loader = ParquetLoader::new(ParquetLoader::default_path());
    if !loader.available_symbols().iter().any(|s| s == "HYPEUSDT") {
        eprintln!("SKIP integration_hype_optimizer_max_dd_filter");
        return;
    }

    let start_time = 1_767_225_600_000;
    let end_time = 1_781_366_399_000;

    let store = Arc::new(
        loader
            .load("HYPEUSDT", start_time, end_time)
            .expect("загрузка HYPEUSDT"),
    );

    let base_config = BacktestConfig {
        exchange: Default::default(),
        symbol: "HYPEUSDT".to_string(),
        initial_balance: 1_000.0,
        commission_pct: 0.1,
        leverage: 10.0,
        start_time,
        end_time,
        strategy: StrategyConfig::GridBot(GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 2.0,
            take_profit_pct: 1.0,
            max_so: 10,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }),
        strategy_type: Default::default(),
        rsi_filter: Default::default(),
        pump_filter: Default::default(),
        sma_filter: Default::default(),
            grid_timeframe_ms: None,
    };

    let grid = ParameterGrid {
        take_profit_pct: ParameterRange::fixed("tp", vec![1.0, 2.0]),
        base_order_pct: ParameterRange::fixed("bo", vec![2.0]),
        max_so: ParameterRange::fixed("so", vec![10.0]),
        so_step_pct: ParameterRange::fixed("sp", vec![1.0]),
        so_volume_scale: ParameterRange::fixed("vs", vec![1.3]),
        so_step_scale: ParameterRange::fixed("ss", vec![1.1]),
    };

    let optimizer = OptimizerRunner::new(store, base_config, OptimizationTarget::MaxReturn);
    let out = optimizer
        .run_with_config(
            &grid,
            OptimizerRunConfig {
                max_drawdown_limit: Some(90.0),
                top_k_cache: DEFAULT_TOP_K_CACHE,
                cancel: Arc::new(AtomicBool::new(false)),
            },
            None,
            None,
        )
        .expect("optimizer run");

    eprintln!("optimizer results: {}", out.table.len());
    assert!(out.table.len() > 0, "ожидаем результаты при max_dd_limit=90");
}

/// Сетка ~288 комбинаций (как в UI) должна давать результаты на HYPEUSDT.
#[test]
fn integration_hype_optimizer_288_grid() {
    use backtester_core::optimizer::parameter_space::{ParameterGrid, ParameterRange};
    use backtester_core::optimizer::runner::{OptimizerRunConfig, OptimizerRunner, DEFAULT_TOP_K_CACHE};
    use backtester_core::optimizer::OptimizationTarget;
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;

    let loader = ParquetLoader::new(ParquetLoader::default_path());
    if !loader.available_symbols().iter().any(|s| s == "HYPEUSDT") {
        eprintln!("SKIP integration_hype_optimizer_288_grid");
        return;
    }

    let start_time = 1_767_225_600_000;
    let end_time = 1_781_366_399_000;

    let store = Arc::new(
        loader
            .load("HYPEUSDT", start_time, end_time)
            .expect("загрузка HYPEUSDT"),
    );

    let base_config = BacktestConfig {
        exchange: Default::default(),
        symbol: "HYPEUSDT".to_string(),
        initial_balance: 1_000.0,
        commission_pct: 0.1,
        leverage: 10.0,
        start_time,
        end_time,
        strategy: StrategyConfig::GridBot(GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 2.0,
            take_profit_pct: 1.0,
            max_so: 10,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }),
        strategy_type: Default::default(),
        rsi_filter: Default::default(),
        pump_filter: Default::default(),
        sma_filter: Default::default(),
            grid_timeframe_ms: None,
    };

    // 6 × 6 × 8 = 288 комбинаций
    let grid = ParameterGrid {
        take_profit_pct: ParameterRange::linear("tp", 0.5, 3.0, 0.5),
        base_order_pct: ParameterRange::linear("bo", 1.0, 6.0, 1.0),
        max_so: ParameterRange::integers("so", 5, 40, 5),
        so_step_pct: ParameterRange::fixed("sp", vec![1.0]),
        so_volume_scale: ParameterRange::fixed("vs", vec![1.3]),
        so_step_scale: ParameterRange::fixed("ss", vec![1.1]),
    };

    assert_eq!(grid.total_combinations(), 288);

    let optimizer = OptimizerRunner::new(store, base_config, OptimizationTarget::MaxReturn);
    let out = optimizer
        .run_with_config(
            &grid,
            OptimizerRunConfig {
                max_drawdown_limit: Some(90.0),
                top_k_cache: DEFAULT_TOP_K_CACHE,
                cancel: Arc::new(AtomicBool::new(false)),
            },
            None,
            None,
        )
        .expect("optimizer run");

    eprintln!(
        "288-grid optimizer: collected {}/{}",
        out.table.len(),
        out.attempted
    );
    assert!(out.table.len() > 0,
        "288-grid: ожидаем хотя бы один результат при max_dd_limit=90, got 0"
    );
}

/// Синтетический крах цены должен ликвидировать счёт и остановить прогон.
#[test]
fn integration_liquidation_stops_backtest() {
    use backtester_core::backtest::engine::BacktestEngine;
    use backtester_core::data::DataFeed;
    use backtester_core::execution::ExecutionSimulator;
    use backtester_core::portfolio::PortfolioManager;
    use backtester_core::price_path::{OhlcPriceModel, PricePathMode};
    use backtester_core::strategy::base::{Strategy, StrategyAction};
    use backtester_core::types::{Account, Fill, MarketPrice, Side};
    use std::sync::Arc;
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

    let candles: Vec<Candle> = (0..3)
        .map(|i| Candle {
            symbol: "BTCUSDT".into(),
            open_time: i * 60_000,
            open: 50.0,
            high: 50.5,
            low: 49.5,
            close: 50.0,
            volume: 1.0,
        })
        .chain([Candle {
            symbol: "BTCUSDT".into(),
            open_time: 3 * 60_000,
            open: 50.0,
            high: 50.5,
            low: 44.0,
            close: 45.0,
            volume: 1.0,
        }])
        .collect();

    let store = Arc::new(ArrowStore::new("BTCUSDT".into(), candles));
    let feed = DataFeed::from_arc(store, 0, 4 * 60_000);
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
        .unwrap();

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
}

/// HEMIUSDT: regression test for phantom short after TP cascade.
/// Before fix, trading stopped on April 2 ~09:25 after last TP closed to 0.
#[test]
fn integration_hemiusdt_full_range() {
    let loader = ParquetLoader::new(ParquetLoader::default_path());
    if !loader.available_symbols().iter().any(|s| s == "HEMIUSDT") {
        eprintln!("SKIP integration_hemiusdt_full_range: нет данных HEMIUSDT");
        return;
    }

    // Full range: 2026-04-01 .. 2026-08-31 UTC
    let start_time = 1_775_097_600_000; // 2026-04-01 00:00 UTC
    let end_time   = 1_788_169_599_000; // 2026-08-31 23:59 UTC

    let store = loader
        .load("HEMIUSDT", start_time, end_time)
        .expect("загрузка HEMIUSDT parquet");
    let candle_count = store.len();
    eprintln!("HEMIUSDT candles loaded: {candle_count}");

    let config = BacktestConfig {
        exchange: Default::default(),
        symbol: "HEMIUSDT".to_string(),
        initial_balance: 1_000.0,
        commission_pct: 0.1,
        leverage: 10.0,
        start_time,
        end_time,
        strategy: StrategyConfig::GridBot(GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 2.0,
            take_profit_pct: 1.0,
            max_so: 5,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }),
        strategy_type: Default::default(),
        rsi_filter: Default::default(),
        pump_filter: Default::default(),
        sma_filter: Default::default(),
        grid_timeframe_ms: None,
    };

    let result = BacktestRunner::new(store)
        .run(&config)
        .expect("бэктест HEMIUSDT");

    assert!(candle_count > 0, "должны быть загружены свечи");
    assert_full_result_invariants(&result, &config, candle_count);

    // There should be trades after the old April 2 stop point
    // (row 1644 in old CSV was the last trade before the bug)
    let apr2_cutoff = 1_775_115_930_000; // 2026-04-02 ~09:25 UTC
    let trades_after_cutoff = result.trade_markers.iter()
        .filter(|t| t.timestamp > apr2_cutoff)
        .count();
    eprintln!("Trades after April 2 cutoff: {trades_after_cutoff}");

    assert!(
        trades_after_cutoff > 0,
        "HEMIUSDT should have trades after April 2 (bug: phantom short stops trading). Got {trades_after_cutoff} trades after cutoff, total trades: {}",
        result.trade_markers.len()
    );
}
