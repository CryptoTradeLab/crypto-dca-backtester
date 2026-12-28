//! # price_path — модель внутрисвечного пути цены (Этап 2)
//!
//! Решает фундаментальную проблему бэктеста:
//! на минутной свече неизвестно что было раньше — High или Low.
//! Для Grid-стратегии это критично: может сработать 5-10 ордеров на одной свече.
//!
//! ## Три режима точности
//!
//! | Режим | Скорость | Точность | Применение |
//! |---|---|---|---|
//! | Fast (ohlc_model) | макс | низкая | быстрый скрининг |
//! | Normal (statistical) | средняя | средняя | основная разработка |
//! | Precise (tick_replay) | низкая | максимальная | финальная валидация |
//!
//! ## Подключение к движку (Этап 2)
//! В `backtest/engine.rs` перед передачей свечи в ExecutionSimulator:
//! ```rust
//! let price_events = self.price_path.resolve(&mp.candle);
//! for pe in price_events {
//!     let fills = self.execution.process_price_event(&pe);
//!     // ...
//! }
//! ```

pub mod ohlc_model;
pub mod statistical;
// pub mod tick_replay; // Этап 2 — реальные тики

pub use ohlc_model::{OhlcPriceModel, PricePathMode};
pub use statistical::StatisticalModel;

use crate::types::Candle;

/// Одно ценовое событие внутри свечи
#[derive(Debug, Clone)]
pub struct PriceEvent {
    /// Временная метка (интерполированная внутри свечи)
    pub timestamp: i64,
    pub price: f64,
    /// Тип события
    pub kind: PriceEventKind,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PriceEventKind {
    Open,
    High,
    Low,
    Close,
}

/// Трейт для всех реализаций PricePathResolver
pub trait PricePathResolver: Send {
    /// Разложить свечу в последовательность ценовых событий
    fn resolve(&self, candle: &Candle) -> Vec<PriceEvent>;
}
