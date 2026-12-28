//! # matching.rs — матчинг ордеров по свече
//!
//! ## Правила исполнения (MVP)
//!
//! **Лимитный ордер:**
//! - Buy Limit исполняется если `candle.low <= order.price`
//! - Sell Limit исполняется если `candle.high >= order.price`
//! - Цена исполнения = цена ордера (мы получаем maker-комиссию)
//!
//! **Маркет-ордер:**
//! - Исполняется по `candle.open` следующей свечи
//! - Цена исполнения = open (без проскальзывания в MVP)
//! - Taker-комиссия
//!
//! ## Детерминизм
//! При нескольких ордерах на одной свече: сортировка по цене ASC для buy,
//! DESC для sell. Одинаковые входные данные → одинаковый результат всегда.

use crate::execution::fees::BybitFees;
use crate::types::{Candle, Fill, Order, Side};

/// Попытаться исполнить лимитный ордер на текущей свече.
/// Возвращает Some(Fill) если исполнился, None если нет.
pub fn try_match_limit(order: &Order, candle: &Candle, fees: &BybitFees) -> Option<Fill> {
    let price = order.price?;

    let matched = match order.side {
        Side::Buy => candle.low <= price,
        Side::Sell => candle.high >= price,
    };

    if !matched {
        return None;
    }

    let commission = fees.calculate(price, order.quantity);

    Some(Fill {
        order_id: order.id,
        symbol: order.symbol.clone(),
        side: order.side,
        fill_price: price,
        quantity: order.quantity,
        commission,
        filled_at: candle.open_time,
        label: order.label.clone(),
    })
}

/// Исполнить маркет-ордер по открытию следующей свечи.
/// `next_open` — цена open следующей свечи.
pub fn execute_market(order: &Order, next_open: f64, timestamp: i64, fees: &BybitFees) -> Fill {
    let commission = fees.calculate(next_open, order.quantity);

    Fill {
        order_id: order.id,
        symbol: order.symbol.clone(),
        side: order.side,
        fill_price: next_open,
        quantity: order.quantity,
        commission,
        filled_at: timestamp,
        label: order.label.clone(),
    }
}

/// Исполнить несколько лимитных ордеров на свече.
/// Возвращает (исполненные Fill, неисполненные ордера).
pub fn match_limit_orders(
    orders: Vec<Order>,
    candle: &Candle,
    fees: &BybitFees,
) -> (Vec<Fill>, Vec<Order>) {
    let mut fills = Vec::new();
    let mut pending = Vec::new();

    // Buy и Sell обрабатываем отдельно — детерминированный порядок (контракт execution)
    let (mut buys, mut sells): (Vec<Order>, Vec<Order>) =
        orders.into_iter().partition(|o| o.side == Side::Buy);

    buys.sort_by(|a, b| {
        let pa = a.price.unwrap_or(0.0);
        let pb = b.price.unwrap_or(0.0);
        pb.partial_cmp(&pa).unwrap_or(std::cmp::Ordering::Equal)
    });
    sells.sort_by(|a, b| {
        let pa = a.price.unwrap_or(0.0);
        let pb = b.price.unwrap_or(0.0);
        pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut sorted = buys;
    sorted.append(&mut sells);

    for order in sorted {
        if let Some(fill) = try_match_limit(&order, candle, fees) {
            fills.push(fill);
        } else {
            pending.push(order);
        }
    }

    (fills, pending)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Order, Side};

    fn make_candle(low: f64, high: f64) -> Candle {
        Candle {
            symbol: "BTCUSDT".into(),
            open_time: 1000,
            open: (low + high) / 2.0,
            high,
            low,
            close: (low + high) / 2.0,
            volume: 1.0,
        }
    }

    fn default_fees() -> BybitFees {
        BybitFees::from_commission_pct(0.1)
    }

    #[test]
    fn test_buy_limit_triggers() {
        let order = Order::limit("BTCUSDT", Side::Buy, 49_500.0, 0.1);
        let candle = make_candle(49_000.0, 51_000.0); // low < 49500 ✓
        assert!(try_match_limit(&order, &candle, &default_fees()).is_some());
    }

    #[test]
    fn test_buy_limit_no_trigger() {
        let order = Order::limit("BTCUSDT", Side::Buy, 48_000.0, 0.1);
        let candle = make_candle(49_000.0, 51_000.0); // low > 48000 ✗
        assert!(try_match_limit(&order, &candle, &default_fees()).is_none());
    }

    #[test]
    fn test_sell_limit_triggers() {
        let order = Order::limit("BTCUSDT", Side::Sell, 50_500.0, 0.1);
        let candle = make_candle(49_000.0, 51_000.0); // high > 50500 ✓
        assert!(try_match_limit(&order, &candle, &default_fees()).is_some());
    }

    #[test]
    fn test_mixed_side_deterministic_order() {
        let buy_low = Order::limit("BTCUSDT", Side::Buy, 49_000.0, 0.1);
        let buy_high = Order::limit("BTCUSDT", Side::Buy, 49_500.0, 0.1);
        let sell_tp = Order::limit("BTCUSDT", Side::Sell, 50_500.0, 0.1);
        let candle = make_candle(48_500.0, 51_000.0);

        let (fills, pending) =
            match_limit_orders(vec![buy_low, sell_tp, buy_high], &candle, &default_fees());
        assert_eq!(fills.len(), 3);
        assert!(pending.is_empty());
        // Buy DESC: сначала 49500, потом 49000; затем Sell
        assert_eq!(fills[0].fill_price, 49_500.0);
        assert_eq!(fills[1].fill_price, 49_000.0);
        assert_eq!(fills[2].fill_price, 50_500.0);
    }
}
