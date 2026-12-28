//! # types.rs — типы сообщений для Tauri IPC
//!
//! Все структуры должны быть Serialize + Deserialize.
//! Используются для передачи данных между Rust-ядром и Svelte UI.

use serde::Serialize;

pub use crate::types::{
    BacktestConfig, PumpFilterConfig, RsiFilterConfig, RsiSource, SmaFilterConfig, StrategyType,
};

/// Запрос бэктеста из UI — зеркало `BacktestConfig` с полями фильтров.
pub type BacktestRequest = BacktestConfig;

/// Статус прогона (для будущего стриминга прогресса)
#[derive(Debug, Clone, Serialize)]
pub struct RunProgress {
    /// Прогресс в % [0.0 .. 100.0]
    pub progress_pct: f64,
    /// Текущий timestamp обрабатываемой свечи
    pub current_ts: i64,
    /// Текущее equity
    pub current_equity: f64,
}

/// Ошибка для UI
#[derive(Debug, Serialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
}
