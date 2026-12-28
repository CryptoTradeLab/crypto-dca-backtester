//! # optimizer — параллельный перебор параметров (Этап 2)
//!
//! Запускает тысячи прогонов с разными параметрами стратегии.
//! Использует rayon для параллельного выполнения.
//!
//! ## Ключевые принципы
//! - ArrowStore передаётся как Arc<> — без копирования данных
//! - Каждый поток держит только своё состояние портфеля (~несколько КБ)
//! - Результаты агрегируются в общую таблицу
//!
//! ## Подключение (Этап 2)
//! Добавить в Cargo.toml: rayon = "1"

pub mod parameter_space;
pub mod metrics;
pub mod cache;
pub mod runner;

pub use parameter_space::{ParameterGrid, ParameterRange};
pub use metrics::{OptimizationResult, OptimizedConfig, OptimizationTable, OptimizationTarget};
pub use cache::{backtest_cache_key, BacktestCache};
pub use runner::{OptimizerOutput, OptimizerRunConfig, OptimizerRunner, DEFAULT_TOP_K_CACHE};
