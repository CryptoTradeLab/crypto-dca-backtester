//! # strategy — торговые стратегии
//!
//! ## Состав (MVP)
//! - `base` — trait Strategy, общий интерфейс
//! - `gridbot` — Grid Bot FSM стратегия (порт из Pine Script GridBot FSM v3)
//!
//! ## Этап 2
//! - `signals` — индикаторы (MA, RSI)
//! - Lua runtime для пользовательских стратегий

pub mod base;
pub mod gridbot;
pub mod gridbot_filter;

pub use base::Strategy;
pub use gridbot::GridBotStrategy;
pub use gridbot_filter::{GridBotFilterStrategy, PumpFilter, RsiFilter, RsiSource, SmaFilter};
