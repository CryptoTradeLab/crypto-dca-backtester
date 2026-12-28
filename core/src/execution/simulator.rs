//! # simulator.rs — диспетчер исполнения ордеров
//!
//! Хранит книгу активных ордеров. На каждую свечу:
//! 1. Исполняет маркет-ордера по open
//! 2. Матчит лимитные ордера по high/low
//! 3. Возвращает список Fill для PortfolioManager

use crate::execution::fees::BybitFees;
use crate::execution::matching::{execute_market, match_limit_orders};
use crate::price_path::{PriceEvent, PriceEventKind};
use crate::types::{Candle, Fill, Order, OrderType, Side};

pub struct ExecutionSimulator {
    fees: BybitFees,
    /// Активные лимитные ордера ожидающие исполнения
    pending_limits: Vec<Order>,
    /// Маркет-ордера ожидающие следующей свечи
    pending_markets: Vec<Order>,
    /// Лимиты, висевшие к началу текущей свечи. Только они могут исполниться
    /// по цене открытия, если свеча открылась уже за их уровнем.
    open_eligible: std::collections::HashSet<uuid::Uuid>,
}

impl ExecutionSimulator {
    /// Создать симулятор с заданной комиссией в % (например 0.1 = 0.1%)
    pub fn new(commission_pct: f64) -> Self {
        ExecutionSimulator {
            fees: BybitFees::from_commission_pct(commission_pct),
            pending_limits: Vec::new(),
            pending_markets: Vec::new(),
            open_eligible: std::collections::HashSet::new(),
        }
    }

    /// Начало новой свечи: запомнить лимиты, которые висят к её открытию.
    ///
    /// Если свеча открылась уже за уровнем такого лимита (цена ниже buy-лимита
    /// или выше sell-лимита), на бирже он исполнится сразу по рынку — то есть
    /// по цене открытия, а не по цене лимита. Так бывает, когда лимит
    /// переставили на закрытии свечи и новый уровень оказался по другую
    /// сторону от цены. Лимиты, поставленные уже внутри свечи, по цене
    /// открытия не исполняются: открытие было раньше, чем они появились.
    pub fn begin_candle(&mut self) {
        self.open_eligible = self.pending_limits.iter().map(|o| o.id).collect();
    }

    /// Рассчитать комиссию за сделку по цене и объёму.
    pub fn fee_for(&self, fill_price: f64, quantity: f64) -> f64 {
        self.fees.calculate(fill_price, quantity)
    }

    /// Принять ордер от стратегии
    pub fn place_order(&mut self, order: Order) {
        match order.order_type {
            OrderType::Market => self.pending_markets.push(order),
            OrderType::Limit => self.pending_limits.push(order),
        }
    }

    /// Отменить ордер по ID
    pub fn cancel_order(&mut self, order_id: uuid::Uuid) -> bool {
        let before = self.pending_limits.len();
        self.pending_limits.retain(|o| o.id != order_id);
        self.pending_limits.len() < before
    }

    /// Изменить цену и количество активного лимитного ордера по ID
    pub fn modify_order(&mut self, order_id: uuid::Uuid, price: f64, quantity: f64) -> bool {
        if let Some(order) = self.pending_limits.iter_mut().find(|o| o.id == order_id) {
            order.price = Some(price);
            order.quantity = quantity;
            true
        } else {
            false
        }
    }

    /// Есть ли активные лимитные ордера.
    pub fn has_pending_limits(&self) -> bool {
        !self.pending_limits.is_empty()
    }

    /// Обработать одно ценовое событие внутри свечи (PricePathResolver).
    ///
    /// - Open: исполняет маркет-ордера по цене open
    /// - Все события: матчит лимиты, достигнутые на этой точке пути
    pub fn process_price_event(&mut self, event: &PriceEvent, _candle: &Candle) -> Vec<Fill> {
        // Быстрый выход: нечего матчить на этом событии.
        let need_markets = event.kind == PriceEventKind::Open && !self.pending_markets.is_empty();
        if !need_markets && self.pending_limits.is_empty() {
            return Vec::new();
        }

        let mut fills = Vec::new();

        if need_markets {
            let markets = std::mem::take(&mut self.pending_markets);
            for order in markets {
                fills.push(execute_market(
                    &order,
                    event.price,
                    event.timestamp,
                    &self.fees,
                ));
            }
        }

        if !self.pending_limits.is_empty() {
            let limits = std::mem::take(&mut self.pending_limits);
            let (limit_fills, remaining) =
                Self::match_limits_at_price(limits, event, &self.fees, &self.open_eligible);
            fills.extend(limit_fills);
            self.pending_limits = remaining;
        }

        fills
    }

    /// Матчинг лимитов на одной точке внутрисвечного пути.
    ///
    /// Без partition/sort: для Grid ордера уже стоят в порядке постановки
    /// (SO1→SO2→… / L0→LSO1→…), а Buy и Sell на одной цене почти никогда
    /// не матчатся одновременно. Линейный проход сохраняет относительный
    /// порядок неисполненных ордеров.
    fn match_limits_at_price(
        orders: Vec<Order>,
        event: &PriceEvent,
        fees: &BybitFees,
        open_eligible: &std::collections::HashSet<uuid::Uuid>,
    ) -> (Vec<Fill>, Vec<Order>) {
        let mut fills = Vec::new();
        let mut pending = Vec::with_capacity(orders.len());

        for order in orders {
            let at_open = event.kind == PriceEventKind::Open && open_eligible.contains(&order.id);
            if let Some(fill) = Self::try_match_at_price(&order, event, fees, at_open) {
                fills.push(fill);
            } else {
                pending.push(order);
            }
        }

        (fills, pending)
    }

    /// Проверить исполнение лимита на конкретной цене внутри свечи.
    fn try_match_at_price(
        order: &Order,
        event: &PriceEvent,
        fees: &BybitFees,
        at_open: bool,
    ) -> Option<Fill> {
        let limit_price = order.price?;

        let matched = match order.side {
            Side::Buy => event.price <= limit_price,
            Side::Sell => event.price >= limit_price,
        };

        if !matched {
            return None;
        }

        // Свеча открылась уже за уровнем висевшего лимита → исполнение по рынку
        // (по цене открытия, она лучше цены лимита). Иначе — по цене лимита.
        let fill_price = if at_open {
            match order.side {
                Side::Buy => event.price.min(limit_price),
                Side::Sell => event.price.max(limit_price),
            }
        } else {
            limit_price
        };
        let commission = fees.calculate(fill_price, order.quantity);

        Some(Fill {
            order_id: order.id,
            symbol: order.symbol.clone(),
            side: order.side,
            fill_price,
            quantity: order.quantity,
            commission,
            filled_at: event.timestamp,
            label: order.label.clone(),
        })
    }

    /// Обработать свечу: исполнить все подходящие ордера.
    ///
    /// Порядок:
    /// 1. Маркет-ордера из предыдущей свечи → исполняются по open текущей
    /// 2. Лимитные ордера → матчинг по high/low текущей свечи
    ///
    /// Возвращает список Fill (может быть пустым)
    pub fn process_candle(&mut self, candle: &Candle) -> Vec<Fill> {
        let mut fills = Vec::new();

        // 1. Исполняем маркет-ордера по open текущей свечи
        let markets = std::mem::take(&mut self.pending_markets);
        for order in markets {
            fills.push(execute_market(&order, candle.open, candle.open_time, &self.fees));
        }

        // 2. Матчим лимитные ордера
        let limits = std::mem::take(&mut self.pending_limits);
        let (limit_fills, remaining) = match_limit_orders(limits, candle, &self.fees);
        fills.extend(limit_fills);
        self.pending_limits = remaining;

        fills
    }

    /// Количество активных ордеров
    pub fn active_order_count(&self) -> usize {
        self.pending_limits.len() + self.pending_markets.len()
    }

    /// Все активные лимитные ордера (для отображения на графике)
    pub fn active_limits(&self) -> &[Order] {
        &self.pending_limits
    }

    /// Отменить все ордера (при завершении бэктеста)
    pub fn cancel_all(&mut self) {
        self.pending_limits.clear();
        self.pending_markets.clear();
    }

    /// Проверить лимитные ордера, размещённые на текущей свече (контракт backtest_engine).
    pub fn match_pending_limits(&mut self, candle: &Candle) -> Vec<Fill> {
        let limits = std::mem::take(&mut self.pending_limits);
        let (limit_fills, remaining) = match_limit_orders(limits, candle, &self.fees);
        self.pending_limits = remaining;
        limit_fills
    }
}

impl Default for ExecutionSimulator {
    fn default() -> Self {
        Self::new(0.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Side;
    use uuid::Uuid;

    fn limit(side: Side, price: f64, qty: f64, label: &str) -> Order {
        Order::limit("BTCUSDT", side, price, qty).with_label(label)
    }

    fn candle() -> Candle {
        Candle { symbol: "BTCUSDT".into(), open_time: 0, open: 95.0, high: 106.0,
                 low: 94.0, close: 100.0, volume: 1.0 }
    }

    fn open_at(price: f64) -> PriceEvent {
        PriceEvent { timestamp: 0, price, kind: PriceEventKind::Open }
    }

    #[test]
    fn limit_pending_at_open_fills_at_better_open_price() {
        // buy-лимит 100 висел к открытию, свеча открылась на 95 → покупка по 95
        let mut sim = ExecutionSimulator::new(0.1);
        sim.place_order(limit(Side::Buy, 100.0, 1.0, "L0"));
        sim.begin_candle();
        let fills = sim.process_price_event(&open_at(95.0), &candle());
        assert_eq!(fills.len(), 1);
        assert!((fills[0].fill_price - 95.0).abs() < 1e-12);
        // sell-лимит 100 при открытии на 105 → продажа по 105
        let mut sim = ExecutionSimulator::new(0.1);
        sim.place_order(limit(Side::Sell, 100.0, 1.0, "TPL"));
        sim.begin_candle();
        let fills = sim.process_price_event(&open_at(105.0), &candle());
        assert!((fills[0].fill_price - 105.0).abs() < 1e-12);
    }

    #[test]
    fn limit_placed_inside_candle_fills_at_limit_price() {
        // лимит появился уже внутри свечи — открытие было раньше него
        let mut sim = ExecutionSimulator::new(0.1);
        sim.begin_candle();
        sim.place_order(limit(Side::Buy, 100.0, 1.0, "SO1"));
        let fills = sim.process_price_event(&open_at(95.0), &candle());
        assert!((fills[0].fill_price - 100.0).abs() < 1e-12);
    }

    #[test]
    fn intrabar_touch_fills_at_limit_price() {
        let mut sim = ExecutionSimulator::new(0.1);
        sim.place_order(limit(Side::Buy, 100.0, 1.0, "L0"));
        sim.begin_candle();
        let low = PriceEvent { timestamp: 15_000, price: 94.0, kind: PriceEventKind::Low };
        let fills = sim.process_price_event(&low, &candle());
        assert!((fills[0].fill_price - 100.0).abs() < 1e-12);
    }

    #[test]
    fn empty_book_returns_no_fills() {
        let mut sim = ExecutionSimulator::new(0.1);
        let pe = PriceEvent {
            timestamp: 0,
            price: 50_000.0,
            kind: PriceEventKind::High,
        };
        assert!(sim.process_price_event(&pe, &Candle {
            symbol: "BTCUSDT".into(),
            open_time: 0,
            open: 50_000.0,
            high: 51_000.0,
            low: 49_000.0,
            close: 50_500.0,
            volume: 1.0,
        }).is_empty());
    }

    #[test]
    fn matches_buy_and_keeps_unmatched_order() {
        let mut sim = ExecutionSimulator::new(0.1);
        let so = limit(Side::Buy, 49_000.0, 0.1, "SO1");
        let tp_id = Uuid::new_v4();
        let mut tp = limit(Side::Sell, 51_000.0, 0.1, "TP");
        tp.id = tp_id;
        sim.place_order(so);
        sim.place_order(tp);

        let pe = PriceEvent {
            timestamp: 1,
            price: 49_000.0,
            kind: PriceEventKind::Low,
        };
        let candle = Candle {
            symbol: "BTCUSDT".into(),
            open_time: 0,
            open: 50_000.0,
            high: 50_500.0,
            low: 49_000.0,
            close: 49_500.0,
            volume: 1.0,
        };
        let fills = sim.process_price_event(&pe, &candle);
        assert_eq!(fills.len(), 1);
        assert_eq!(fills[0].label.as_deref(), Some("SO1"));
        assert_eq!(sim.active_limits().len(), 1);
        assert_eq!(sim.active_limits()[0].id, tp_id);
    }
}
