use std::sync::Arc;

use backtester_core::{
    backtest::{engine::BacktestEngine, run_options::BacktestRunOptions},
    data::{ArrowStore, DataFeed},
    execution::ExecutionSimulator,
    portfolio::PortfolioManager,
    price_path::StatisticalModel,
    strategy::GridBotStrategy,
    types::{Candle, GridBotConfig, GridDirection},
};

#[test]
fn original_grid_opens_only_one_new_base_order_after_take_profit() {
    let symbol = "BTCUSDT";
    let start = 1_735_689_600_000;
    let prices = [
        (100.0, 100.2, 99.9, 100.0),
        (100.0, 101.0, 99.9, 100.0),
        (100.0, 102.5, 99.9, 101.8),
        (101.8, 102.0, 101.0, 101.5),
    ];
    for short in [false, true] {
        let candles = prices
            .iter()
            .enumerate()
            .map(|(index, &(open, high, low, close))| {
                let (open, high, low, close) = if short {
                    (200.0 - open, 200.0 - low, 200.0 - high, 200.0 - close)
                } else {
                    (open, high, low, close)
                };
                Candle {
                    symbol: symbol.into(),
                    open_time: start + index as i64 * 60_000,
                    open,
                    high,
                    low,
                    close,
                    volume: 1.0,
                }
            })
            .collect();
        let store = Arc::new(ArrowStore::new(symbol.into(), candles));
        for options in [
            BacktestRunOptions::full(),
            BacktestRunOptions::optimizer(None),
        ] {
            let strategy = GridBotStrategy::new(GridBotConfig {
                direction: if short {
                    GridDirection::Short
                } else {
                    GridDirection::Long
                },
                base_order_pct: 12.0,
                take_profit_pct: 1.6,
                max_so: 20,
                so_step_pct: 1.4,
                so_volume_scale: 1.5,
                so_step_scale: 1.1,
            });
            let result = BacktestEngine::new(
                DataFeed::from_arc(Arc::clone(&store), start, start + 239_999),
                PortfolioManager::with_symbol(1000.0, 75.0, symbol),
                ExecutionSimulator::new(0.1),
                Box::new(strategy),
            )
            .with_price_path(Box::new(StatisticalModel::new(85.0)))
            .run_with_options(options);
            let fills: Vec<_> = result
                .fills
                .iter()
                .filter_map(|fill| fill.label.as_deref())
                .collect();
            assert_eq!(fills, ["BO", "TP +1.6%", "BO"]);
            let open_size = result.final_account.position(symbol).unwrap().size;
            assert_eq!(open_size, result.fills.last().unwrap().quantity);
        }
    }
}
