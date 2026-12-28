//! # backtester-core
//!
//! Вычислительное ядро бэктестера криптовалютных стратегий.
//!
//! ## Архитектура (Этап 1 — MVP)
//!
//! ```text
//! DataFeed (arrow_store + parquet_loader + feed)
//!     │  MarketPrice(symbol, ts, candle)
//!     ▼
//! StrategyEngine (strategy/dca.rs)
//!     │  Vec<Order>
//!     ▼
//! ExecutionSimulator (execution/)
//!     │  Vec<Fill>
//!     ▼
//! PortfolioManager (portfolio/)
//!     │  Account (обновлённый баланс, позиции)
//!     ▼
//! BacktestResult (metrics + equity_curve + trade_markers)
//!     │
//! UIBridge (api/tauri_bridge.rs)
//! ```
//!
//! ## Правила для ИИ-агента
//!
//! 1. Все типы данных — только в `types.rs`. Не создавай новые структуры в модулях.
//! 2. Один файл — одна ответственность. Максимум ~150 строк.
//! 3. Перед реализацией модуля прочитай его `contract.md` в папке `contracts/`.
//! 4. Каждая публичная функция должна иметь doc-комментарий `///`.
//! 5. Ошибки возвращать через `crate::types::Result<T>`, не паниковать.

// Портативные пути (всё рядом с exe)
pub mod paths;

// Общие типы — читать первым
pub mod types;

// Слой данных
pub mod data;

// Портфель и PnL
pub mod portfolio;

// Исполнение ордеров
pub mod execution;

// Стратегии
pub mod strategy;

// Главный цикл бэктеста
pub mod backtest;

// Мост к UI (Tauri IPC)
pub mod api;

// ── Этап 2 — раскомментировать по мере готовности ──────────────────────────
pub mod event_store;     // журнал событий прогона
pub mod price_path;      // модель внутрисвечного пути цены (для Grid)
pub mod optimizer;       // параллельный перебор параметров
pub mod storage;         // SQLite: история оптимизаций

// Реэкспорт ключевых типов для удобства
pub use types::{
    Account, BacktestConfig, BacktestMetrics, BacktestResult,
    Candle, GridBotConfig, GridDirection, EquityPoint, Fill, MarketPrice,
    Order, OrderStatus, OrderType, Position, Side, StrategyConfig,
    SmaFilterConfig, TradeMarker, BacktesterError, Result,
};
