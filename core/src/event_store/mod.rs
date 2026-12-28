//! # event_store — журнал событий прогона (Этап 2)
//!
//! Сохраняет полный поток событий каждого прогона в Parquet.
//! Используется для:
//! - Воспроизведения (replay) любого прогона пошагово
//! - Дебага через ИИ-агента: точно известно что произошло и когда
//! - Сверки с реальными данными биржи (ExchangeValidation)
//!
//! ## Подключение к движку (Этап 2)
//! В `backtest/engine.rs` после каждого события добавить:
//! ```rust
//! if let Some(store) = &mut self.event_store {
//!     store.append(Event::OrderFilled(fill.clone()));
//! }
//! ```

pub mod store;
pub mod replay;
pub mod types;

pub use store::EventStore;
pub use types::Event;
