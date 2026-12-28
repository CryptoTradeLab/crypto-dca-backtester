//! # backtest — главный цикл бэктеста

pub mod engine;
pub mod run_options;
pub mod runner;

pub use run_options::BacktestRunOptions;
pub use runner::BacktestRunner;
