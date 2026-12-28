//! # types.rs — типы событий EventStore
//!
//! Все события которые может сгенерировать движок за один прогон.
//! Полный поток событий = полное воспроизведение прогона.

use crate::types::{Candle, Fill, Order, Side};
use serde::{Deserialize, Serialize};

/// Одно событие прогона
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Event {
    /// Новая свеча от DataFeed
    MarketPrice {
        timestamp: i64,
        symbol: String,
        open: f64,
        high: f64,
        low: f64,
        close: f64,
        volume: f64,
    },

    /// Стратегия разместила ордер
    OrderPlaced {
        timestamp: i64,
        order_id: String,
        symbol: String,
        side: Side,
        price: Option<f64>,
        quantity: f64,
        label: Option<String>,
    },

    /// Ордер исполнен
    OrderFilled {
        timestamp: i64,
        fill: Fill,
        /// Баланс после исполнения
        balance_after: f64,
        /// Equity после исполнения
        equity_after: f64,
    },

    /// Ордер отменён
    OrderCancelled {
        timestamp: i64,
        order_id: String,
        reason: String,
    },

    /// Снапшот состояния портфеля (каждые 10k свечей)
    PortfolioSnapshot {
        timestamp: i64,
        balance: f64,
        equity: f64,
        position_size: f64,
        avg_entry_price: f64,
        unrealized_pnl: f64,
        drawdown_pct: f64,
    },

    // Этап 2 — расширения:
    // FundingCharged { timestamp, symbol, amount, rate }
    // Liquidation { timestamp, symbol, position_size, price }
}

impl Event {
    /// Timestamp события для сортировки
    pub fn timestamp(&self) -> i64 {
        match self {
            Event::MarketPrice { timestamp, .. } => *timestamp,
            Event::OrderPlaced { timestamp, .. } => *timestamp,
            Event::OrderFilled { timestamp, .. } => *timestamp,
            Event::OrderCancelled { timestamp, .. } => *timestamp,
            Event::PortfolioSnapshot { timestamp, .. } => *timestamp,
        }
    }

    /// Имя типа события для фильтрации
    pub fn event_type(&self) -> &str {
        match self {
            Event::MarketPrice { .. } => "MarketPrice",
            Event::OrderPlaced { .. } => "OrderPlaced",
            Event::OrderFilled { .. } => "OrderFilled",
            Event::OrderCancelled { .. } => "OrderCancelled",
            Event::PortfolioSnapshot { .. } => "PortfolioSnapshot",
        }
    }
}
