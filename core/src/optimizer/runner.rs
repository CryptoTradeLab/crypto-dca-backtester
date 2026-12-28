//! # runner.rs вЂ” РїР°СЂР°Р»Р»РµР»СЊРЅС‹Р№ РїРµСЂРµР±РѕСЂ РїР°СЂР°РјРµС‚СЂРѕРІ GridBot

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

use rayon::prelude::*;

use crate::backtest::run_options::BacktestRunOptions;
use crate::backtest::runner::BacktestRunner;
use crate::data::ArrowStore;
use crate::optimizer::cache::{backtest_cache_key, BacktestCache};
use crate::optimizer::metrics::{OptimizationTable, OptimizationTarget, OptimizedConfig};
use crate::optimizer::parameter_space::ParameterGrid;
use crate::types::{BacktestConfig, BacktestMetrics, GridBotConfig, Result, StrategyConfig};

/// РљРѕР»Р±СЌРє РїСЂРѕРіСЂРµСЃСЃР°: completed / total.
pub type ProgressCallback = Box<dyn Fn(usize, usize) + Send + Sync>;

/// РЎРєРѕР»СЊРєРѕ top-K РїСЂРѕРіРѕРЅРѕРІ РєСЌС€РёСЂРѕРІР°С‚СЊ СЃ РїРѕР»РЅС‹Рј BacktestResult.
pub const DEFAULT_TOP_K_CACHE: usize = 5;

/// Р РµР·СѓР»СЊС‚Р°С‚ СЂР°Р±РѕС‚С‹ РѕРїС‚РёРјРёР·Р°С‚РѕСЂР°.
pub struct OptimizerOutput {
    pub table: OptimizationTable,
    pub cancelled: bool,
    pub attempted: usize,
}

/// РџР°СЂР°РјРµС‚СЂС‹ Р·Р°РїСѓСЃРєР° РѕРїС‚РёРјРёР·Р°С‚РѕСЂР°.
pub struct OptimizerRunConfig {
    pub max_drawdown_limit: Option<f64>,
    pub top_k_cache: usize,
    pub cancel: Arc<AtomicBool>,
}

pub struct OptimizerRunner {
    store: Arc<ArrowStore>,
    base_config: BacktestConfig,
    target: OptimizationTarget,
}

impl OptimizerRunner {
    pub fn new(
        store: Arc<ArrowStore>,
        base_config: BacktestConfig,
        target: OptimizationTarget,
    ) -> Self {
        OptimizerRunner {
            store,
            base_config,
            target,
        }
    }

    pub fn run(&self, grid: &ParameterGrid) -> Result<OptimizerOutput> {
        self.run_with_config(grid, OptimizerRunConfig {
            max_drawdown_limit: None,
            top_k_cache: DEFAULT_TOP_K_CACHE,
            cancel: Arc::new(AtomicBool::new(false)),
        }, None, None)
    }

    pub fn run_with_progress(
        &self,
        grid: &ParameterGrid,
        on_progress: Option<ProgressCallback>,
    ) -> Result<OptimizerOutput> {
        self.run_with_config(grid, OptimizerRunConfig {
            max_drawdown_limit: None,
            top_k_cache: DEFAULT_TOP_K_CACHE,
            cancel: Arc::new(AtomicBool::new(false)),
        }, on_progress, None)
    }

    /// РџРµСЂРµР±РѕСЂ СЃРµС‚РєРё: metrics-only, early DD abort, РѕС‚РјРµРЅР°, РєСЌС€ top-K.
    pub fn run_with_config(
        &self,
        grid: &ParameterGrid,
        run_cfg: OptimizerRunConfig,
        on_progress: Option<ProgressCallback>,
        cache: Option<&BacktestCache>,
    ) -> Result<OptimizerOutput> {
        let configs: Vec<GridBotConfig> = grid.iter().collect();
        let total = configs.len();
        let opts = BacktestRunOptions::optimizer(run_cfg.max_drawdown_limit);

        tracing::info!("РћРїС‚РёРјРёР·Р°С‚РѕСЂ: Р·Р°РїСѓСЃРє {} РєРѕРјР±РёРЅР°С†РёР№", total);

        let store = Arc::clone(&self.store);
        let base_config = self.base_config.clone();
        let completed = AtomicUsize::new(0);
        let skipped_cancel = AtomicUsize::new(0);
        let skipped_abort = AtomicUsize::new(0);
        let skipped_error = AtomicUsize::new(0);
        let cancel = run_cfg.cancel;

        let collected: Vec<(GridBotConfig, BacktestMetrics)> = configs
            .par_iter()
            .filter_map(|gb_config| {
                let done = completed.fetch_add(1, Ordering::Relaxed) + 1;
                if let Some(ref cb) = on_progress {
                    cb(done, total);
                }

                if cancel.load(Ordering::Relaxed) {
                    skipped_cancel.fetch_add(1, Ordering::Relaxed);
                    return None;
                }

                let mut config = base_config.clone();
                config.strategy = StrategyConfig::GridBot(gb_config.clone());

                let runner = BacktestRunner::with_shared_store(Arc::clone(&store));
                let result = match runner.run_with_options(&config, opts) {
                    Ok(result) => result,
                    Err(e) => {
                        skipped_error.fetch_add(1, Ordering::Relaxed);
                        tracing::warn!("РћРїС‚РёРјРёР·Р°С‚РѕСЂ: РїСЂРѕРіРѕРЅ РїСЂРѕРїСѓС‰РµРЅ вЂ” {e}");
                        return None;
                    }
                };

                if result.aborted_by_drawdown {
                    skipped_abort.fetch_add(1, Ordering::Relaxed);
                    return None;
                }

                Some((gb_config.clone(), result.metrics))
            })
            .collect();

        let cancelled = cancel.load(Ordering::Relaxed);

        let mut table = OptimizationTable::new(self.target);
        for (config, metrics) in collected {
            table.push(OptimizedConfig::GridBot(config), metrics);
        }
        table.sort();
        table.compute_quality_scores();

        if let Some(cache) = cache {
            let top_k = run_cfg.top_k_cache.max(1);
            let top = table.top(top_k);
            for entry in top {
                let mut config = base_config.clone();
                let OptimizedConfig::GridBot(gb) = &entry.config;
                config.strategy = StrategyConfig::GridBot(gb.clone());
                let runner = BacktestRunner::with_shared_store(Arc::clone(&self.store));
                if let Ok(full) = runner.run(&config) {
                    let key = backtest_cache_key(&config);
                    cache.insert(key, full);
                }
            }
            tracing::info!("РћРїС‚РёРјРёР·Р°С‚РѕСЂ: РІ РєСЌС€ Р·Р°РїРёСЃР°РЅРѕ {} top-K РїСЂРѕРіРѕРЅРѕРІ", top.len());
        }

        tracing::info!(
            "РћРїС‚РёРјРёР·Р°С‚РѕСЂ: Р·Р°РІРµСЂС€РµРЅРѕ {}/{} РїСЂРѕРіРѕРЅРѕРІ{} (РѕС‚РјРµРЅР°={}, dd_abort={}, РѕС€РёР±РєРё={})",
            table.len(),
            total,
            if cancelled { " (РѕСЃС‚Р°РЅРѕРІР»РµРЅРѕ)" } else { "" },
            skipped_cancel.load(Ordering::Relaxed),
            skipped_abort.load(Ordering::Relaxed),
            skipped_error.load(Ordering::Relaxed),
        );

        Ok(OptimizerOutput {
            table,
            cancelled,
            attempted: total,
        })
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::optimizer::parameter_space::ParameterRange;
    use crate::types::{Candle, GridDirection};

    fn make_candles(count: usize) -> Vec<Candle> {
        (0..count)
            .map(|i| {
                let price = 50_000.0 + (i as f64) * 5.0;
                Candle {
                    symbol: "BTCUSDT".into(),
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

    fn base_config() -> BacktestConfig {
        BacktestConfig {
            exchange: Default::default(),
            symbol: "BTCUSDT".into(),
            initial_balance: 1_000.0,
            commission_pct: 0.1,
            leverage: 10.0,
            start_time: 0,
            end_time: 500 * 60_000,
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

    #[test]
    fn test_parallel_grid_runs() {
        let store = Arc::new(ArrowStore::new("BTCUSDT".into(), make_candles(500)));
        let grid = ParameterGrid {
            take_profit_pct: ParameterRange::fixed("tp", vec![0.5, 1.0]),
            base_order_pct: ParameterRange::fixed("bo", vec![5.0]),
            max_so: ParameterRange::fixed("so", vec![3.0]),
            so_step_pct: ParameterRange::fixed("sp", vec![1.0]),
            so_volume_scale: ParameterRange::fixed("vs", vec![1.3]),
            so_step_scale: ParameterRange::fixed("ss", vec![1.1]),
        };

        let optimizer = OptimizerRunner::new(
            store,
            base_config(),
            OptimizationTarget::MaxReturn,
        );

        let out = optimizer.run(&grid).expect("РѕРїС‚РёРјРёР·Р°С†РёСЏ РґРѕР»Р¶РЅР° Р·Р°РІРµСЂС€РёС‚СЊСЃСЏ");
        assert_eq!(out.table.len(), 2);
        assert!(out.table.best().is_some());
    }
}

