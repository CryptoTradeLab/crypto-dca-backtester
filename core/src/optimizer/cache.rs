//! # cache.rs вЂ” РєСЌС€ РїРѕР»РЅС‹С… СЂРµР·СѓР»СЊС‚Р°С‚РѕРІ Р±СЌРєС‚РµСЃС‚Р° РґР»СЏ top-K РѕРїС‚РёРјРёР·Р°С‚РѕСЂР°

use std::collections::HashMap;
use std::sync::Mutex;

use crate::types::{BacktestConfig, BacktestResult, StrategyConfig};

/// РљР»СЋС‡ РєСЌС€Р° РїРѕ РїР°СЂР°РјРµС‚СЂР°Рј РїСЂРѕРіРѕРЅР°.
pub fn backtest_cache_key(config: &BacktestConfig) -> String {
    match &config.strategy {
        StrategyConfig::GridBot(gb) => format!(
            "{}|{}|{}|{}|{}|{}|tf={}|tp={}|bo={}|so={}|step={}|vs={}|ss={}|dir={:?}|st={:?}|rsi={}|pump={}|sma={}:{}:{}",
            config.exchange.cache_key(&config.symbol),
            config.start_time,
            config.end_time,
            config.initial_balance,
            config.commission_pct,
            config.leverage,
            config.grid_timeframe_ms.unwrap_or(0),
            gb.take_profit_pct,
            gb.base_order_pct,
            gb.max_so,
            gb.so_step_pct,
            gb.so_volume_scale,
            gb.so_step_scale,
            gb.direction,
            config.strategy_type,
            config.rsi_filter.enabled,
            config.pump_filter.enabled,
            config.sma_filter.enabled,
            config.sma_filter.length,
            config.sma_filter.shift_pct,
        ),
    }
}

/// Потокобезопасный кэш BacktestResult.
pub struct BacktestCache {
    inner: Mutex<HashMap<String, BacktestResult>>,
}

impl Default for BacktestCache {
    fn default() -> Self {
        Self::new()
    }
}

impl BacktestCache {
    pub fn new() -> Self {
        BacktestCache {
            inner: Mutex::new(HashMap::new()),
        }
    }

    pub fn get(&self, key: &str) -> Option<BacktestResult> {
        self.inner
            .lock()
            .ok()
            .and_then(|m| m.get(key).cloned())
    }

    pub fn insert(&self, key: String, result: BacktestResult) {
        if let Ok(mut m) = self.inner.lock() {
            m.insert(key, result);
        }
    }

    pub fn clear(&self) {
        if let Ok(mut m) = self.inner.lock() {
            m.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::GridBotConfig;
    use crate::types::GridDirection;

    #[test]
    fn cache_key_is_stable() {
        let cfg = BacktestConfig {
            exchange: Default::default(),
            symbol: "BTCUSDT".into(),
            initial_balance: 1000.0,
            commission_pct: 0.1,
            leverage: 10.0,
            start_time: 0,
            end_time: 1000,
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
        let k1 = backtest_cache_key(&cfg);
        let k2 = backtest_cache_key(&cfg);
        assert_eq!(k1, k2);
    }
}

