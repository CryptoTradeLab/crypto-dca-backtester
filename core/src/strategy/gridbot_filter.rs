//! # gridbot_filter.rs — Grid Bot FSM v3 с фильтрами
//!
//! Расширенная версия `gridbot.rs`. Ядро FSM не изменено.
//! Добавлены два опциональных фильтра:
//!
//! ## Фильтр RSI
//! Блокирует открытие BO если RSI не соответствует условию.
//! На SO ордера не влияет.
//!
//! ## Памп фильтр
//! При обнаружении пампа (High-Low за окно > threshold%) бот
//! переходит в режим ожидания TP, затем делает паузу.
//!
//! ## FSM состояния (расширено)
//!
//! ```text
//! Оригинальные состояния (не изменены):
//! IDLE → WAIT_POSITION → BUILD_GRID → PLACE_SO → ACTIVE → WAIT_CLOSE → CANCEL_SO
//!                                                                            │
//!                                                              (памп проверяется ЗДЕСЬ)
//!                                                                            │
//!                                              нет пампа ◄────────────────── ┤
//!                                                  │                         │ памп обнаружен
//!                                                IDLE                   PUMP_PAUSED
//!                                                                            │
//!                                                            (pause_hours истекли)
//!                                                                            │
//!                                                                    PUMP_WAIT_RSI  ← если RSI включён
//!                                                                            │
//!                                                                  (RSI условие)
//!                                                                            │
//!                                                                          IDLE
//! ```
//!
//! Памп проверяется только в момент закрытия позиции по TP:
//! смотрим назад на `pump_window_hours * 60` свечей из истории,
//! берём max(High) и min(Low), если разница выше порога — пауза.
//!
//! ## SO / TP (как в gridbot.rs)
//! - SO выставляются **по одному**: после BO → SO1, после SO1 → SO2, …
//! - TP переставляется только когда меняется средняя (BO/SO fill),
//!   а не на каждой свече
//!
//! ## Проверка корректности
//! При `RsiFilter { enabled: false }` и `PumpFilter { enabled: false }` поведение
//! **идентично** оригинальному `gridbot.rs`. Используй это для A/B сравнения.

use std::collections::VecDeque;

use crate::strategy::base::{Strategy, StrategyAction};
use crate::types::{
    Account, Fill, GridBotConfig, GridDirection, MarketPrice,
    Order, Side,
};
use uuid::Uuid;

// ─────────────────────────────────────────────
// Конфигурация фильтров
// ─────────────────────────────────────────────

/// Источник цены для расчёта RSI
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RsiSource {
    /// Цена закрытия свечи
    Close,
    /// (Open + High + Low + Close) / 4
    Ohlc4,
}

impl Default for RsiSource {
    fn default() -> Self {
        RsiSource::Close
    }
}

/// Конфигурация RSI фильтра
#[derive(Debug, Clone)]
pub struct RsiFilter {
    /// Включить фильтр (false = фильтр не влияет на поведение)
    pub enabled: bool,
    /// Период RSI (default: 7)
    pub length: usize,
    /// Источник цены (default: Close)
    pub source: RsiSource,
    /// Порог для лонга: BO открывается только если RSI < long_threshold (default: 30.0)
    pub long_threshold: f64,
    /// Порог для шорта: BO открывается только если RSI > short_threshold (default: 70.0)
    pub short_threshold: f64,
}

impl Default for RsiFilter {
    fn default() -> Self {
        RsiFilter {
            enabled: false,
            length: 7,
            source: RsiSource::Close,
            long_threshold: 30.0,
            short_threshold: 70.0,
        }
    }
}

/// Конфигурация памп фильтра
#[derive(Debug, Clone)]
pub struct PumpFilter {
    /// Включить фильтр (false = фильтр не влияет на поведение)
    pub enabled: bool,
    /// Окно измерения пампа в часах (default: 24)
    pub pump_window_hours: usize,
    /// Порог пампа в процентах (default: 30.0)
    /// Памп = (max_high - min_low) / min_low * 100 за окно
    pub pump_threshold_pct: f64,
    /// Пауза после закрытия TP в часах (default: 24)
    pub pause_hours: usize,
}

impl Default for PumpFilter {
    fn default() -> Self {
        PumpFilter {
            enabled: false,
            pump_window_hours: 24,
            pump_threshold_pct: 30.0,
            pause_hours: 24,
        }
    }
}

/// Конфигурация SMA фильтра по OHLC4
#[derive(Debug, Clone)]
pub struct SmaFilter {
    /// Включить фильтр (false = фильтр не влияет на поведение)
    pub enabled: bool,
    /// Период SMA
    pub length: usize,
    /// Вертикальное смещение SMA в процентах
    pub shift_pct: f64,
}

impl Default for SmaFilter {
    fn default() -> Self {
        SmaFilter {
            enabled: false,
            length: 6,
            shift_pct: 0.0,
        }
    }
}

// ─────────────────────────────────────────────
// FSM состояния
// ─────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    // ── Оригинальные состояния (не изменены) ──
    /// Ожидание — нет открытой позиции, готовы к новому циклу
    Idle,
    /// Base Order отправлен — ждём реального входа в позицию
    WaitPosition,
    /// Позиция открыта — строим массив уровней SO
    BuildGrid,
    /// Размещаем следующий SO (по одному: SO1, затем после fill — SO2, …)
    PlaceSo,
    /// Позиция активна — TP только при смене средней, ждём закрытия
    Active,
    /// TP исполнен — ждём полного закрытия позиции
    WaitClose,
    /// Отменяем все неисполненные SO, сбрасываем цикл
    CancelSo,

    // ── Новые состояния памп фильтра ──
    /// Пауза после обнаружения пампа в момент закрытия TP
    PumpPaused,
    /// Пауза истекла — ждём RSI условия (только если RSI фильтр включён)
    PumpWaitRsi,
}

// ─────────────────────────────────────────────
// Вспомогательные структуры
// ─────────────────────────────────────────────

#[derive(Debug, Clone)]
struct GridLevel {
    price: f64,
    quantity: f64,
    sent: bool,
    order_id: Option<Uuid>,
    filled: bool,
}

/// Элемент скользящего окна для памп фильтра
#[derive(Debug, Clone, Copy)]
struct CandleWindow {
    high: f64,
    low: f64,
}

// ─────────────────────────────────────────────
// RSI калькулятор (Wilder's smoothing, стандартный)
// ─────────────────────────────────────────────

/// Инкрементальный RSI калькулятор (Wilder's smoothing).
/// Не пересчитывается с нуля на каждой свече.
struct RsiCalc {
    length: usize,
    /// Буфер цен для первичной инициализации (length+1 цен)
    prices: VecDeque<f64>,
    /// Средний gain (Wilder's EMA)
    avg_gain: Option<f64>,
    /// Средний loss (Wilder's EMA)
    avg_loss: Option<f64>,
    /// Инициализирован ли калькулятор
    initialized: bool,
}

impl RsiCalc {
    fn new(length: usize) -> Self {
        RsiCalc {
            length,
            prices: VecDeque::with_capacity(length + 2),
            avg_gain: None,
            avg_loss: None,
            initialized: false,
        }
    }

    /// Добавить новую цену и вернуть текущее значение RSI (None если данных ещё мало)
    fn update(&mut self, price: f64) -> Option<f64> {
        self.prices.push_back(price);

        if !self.initialized {
            // Нужно length+1 цен для первого расчёта (length изменений)
            if self.prices.len() < self.length + 1 {
                return None;
            }

            // Первичная инициализация: простое среднее gain/loss
            let mut sum_gain = 0.0f64;
            let mut sum_loss = 0.0f64;
            let prices: Vec<f64> = self.prices.iter().copied().collect();

            for i in 1..=self.length {
                let change = prices[i] - prices[i - 1];
                if change > 0.0 {
                    sum_gain += change;
                } else {
                    sum_loss += change.abs();
                }
            }

            self.avg_gain = Some(sum_gain / self.length as f64);
            self.avg_loss = Some(sum_loss / self.length as f64);
            self.initialized = true;

            // Не держим лишние данные в буфере
            while self.prices.len() > 2 {
                self.prices.pop_front();
            }
        } else {
            // Инкрементальное обновление (Wilder's smoothing)
            let prev = self.prices[self.prices.len() - 2];
            let change = price - prev;
            let gain = change.max(0.0);
            let loss = (-change).max(0.0);

            let alpha = 1.0 / self.length as f64;
            self.avg_gain = Some(self.avg_gain.unwrap() * (1.0 - alpha) + gain * alpha);
            self.avg_loss = Some(self.avg_loss.unwrap() * (1.0 - alpha) + loss * alpha);

            // Держим только последние 2 цены
            if self.prices.len() > 2 {
                self.prices.pop_front();
            }
        }

        let avg_gain = self.avg_gain.unwrap();
        let avg_loss = self.avg_loss.unwrap();

        if avg_loss < 1e-10 {
            return Some(100.0);
        }

        let rs = avg_gain / avg_loss;
        Some(100.0 - (100.0 / (1.0 + rs)))
    }
}

// ─────────────────────────────────────────────
// SMA калькулятор (OHLC4, rolling sum)
// ─────────────────────────────────────────────

/// Инкрементальный SMA калькулятор по OHLC4.
struct SmaCalc {
    length: usize,
    values: VecDeque<f64>,
    sum: f64,
}

impl SmaCalc {
    fn new(length: usize) -> Self {
        SmaCalc {
            length: length.max(1),
            values: VecDeque::with_capacity(length.max(1) + 1),
            sum: 0.0,
        }
    }

    /// Добавить значение и вернуть SMA, когда окно полностью прогрето.
    fn update(&mut self, value: f64) -> Option<f64> {
        self.values.push_back(value);
        self.sum += value;

        if self.values.len() > self.length {
            if let Some(old) = self.values.pop_front() {
                self.sum -= old;
            }
        }

        if self.values.len() == self.length {
            Some(self.sum / self.length as f64)
        } else {
            None
        }
    }
}

// ─────────────────────────────────────────────
// Кольцевой буфер для памп фильтра
// ─────────────────────────────────────────────

/// Кольцевой буфер последних N минутных свечей (High/Low).
/// Используется для проверки пампа в момент закрытия TP.
struct CandleHistory {
    capacity: usize,
    buffer: VecDeque<CandleWindow>,
}

impl CandleHistory {
    fn new(capacity_minutes: usize) -> Self {
        CandleHistory {
            capacity: capacity_minutes,
            buffer: VecDeque::with_capacity(capacity_minutes + 1),
        }
    }

    /// Добавить свечу в историю (старые вытесняются автоматически)
    fn push(&mut self, high: f64, low: f64) {
        self.buffer.push_back(CandleWindow { high, low });
        if self.buffer.len() > self.capacity {
            self.buffer.pop_front();
        }
    }

    /// Рассчитать % памп по текущему содержимому буфера:
    /// (max_high - min_low) / min_low * 100
    fn pump_pct(&self) -> f64 {
        if self.buffer.is_empty() {
            return 0.0;
        }
        let max_high = self.buffer.iter().map(|c| c.high).fold(f64::NEG_INFINITY, f64::max);
        let min_low  = self.buffer.iter().map(|c| c.low).fold(f64::INFINITY, f64::min);
        if min_low < 1e-10 {
            return 0.0;
        }
        (max_high - min_low) / min_low * 100.0
    }
}

// ─────────────────────────────────────────────
// GridBotFilterStrategy
// ─────────────────────────────────────────────

pub struct GridBotFilterStrategy {
    config: GridBotConfig,
    rsi_filter: RsiFilter,
    pump_filter: PumpFilter,
    sma_filter: SmaFilter,

    // ── Оригинальные поля FSM (не изменены) ──
    state: State,
    allow_cycle: bool,
    was_in_position: bool,
    base_price: Option<f64>,
    avg_entry_price: Option<f64>,
    position_size: f64,
    grid: Vec<GridLevel>,
    bo_order_id: Option<Uuid>,
    tp_order_id: Option<Uuid>,
    /// TP нужно переставить (после BO/SO fill, когда изменилась средняя)
    tp_needs_update: bool,
    cycle_count: usize,

    // ── Состояние RSI фильтра ──
    rsi_calc: RsiCalc,
    /// Последнее вычисленное значение RSI
    last_rsi: Option<f64>,

    // ── Состояние SMA фильтра ──
    sma_calc: SmaCalc,
    /// Последнее сырое значение SMA без shift
    last_sma_price: Option<f64>,

    // ── Состояние памп фильтра ──
    /// Кольцевой буфер последних N минутных свечей для проверки пампа при TP
    candle_history: CandleHistory,
    /// Timestamp (в секундах) когда завершилась последняя позиция при пампе
    pump_tp_close_ts: Option<i64>,
}

impl GridBotFilterStrategy {
    pub fn new(
        config: GridBotConfig,
        rsi_filter: RsiFilter,
        pump_filter: PumpFilter,
        sma_filter: SmaFilter,
    ) -> Self {
        let rsi_length = rsi_filter.length;
        let sma_length = sma_filter.length;
        let pump_minutes = pump_filter.pump_window_hours * 60;
        let pause_minutes = pump_filter.pause_hours * 60;
        // Используем pump_minutes чтобы избежать unused_variable
        let _ = pause_minutes;

        GridBotFilterStrategy {
            rsi_calc: RsiCalc::new(rsi_length),
            candle_history: CandleHistory::new(pump_minutes),
            config,
            rsi_filter,
            pump_filter,
            sma_filter,
            state: State::Idle,
            allow_cycle: true,
            was_in_position: false,
            base_price: None,
            avg_entry_price: None,
            position_size: 0.0,
            grid: Vec::new(),
            bo_order_id: None,
            tp_order_id: None,
            tp_needs_update: false,
            cycle_count: 0,
            last_rsi: None,
            sma_calc: SmaCalc::new(sma_length),
            last_sma_price: None,
            pump_tp_close_ts: None,
        }
    }

    // ── Вспомогательные методы (идентичны gridbot.rs) ──

    fn side(&self) -> Side {
        match self.config.direction {
            GridDirection::Long => Side::Buy,
            GridDirection::Short => Side::Sell,
        }
    }

    fn close_side(&self) -> Side {
        self.side().opposite()
    }

    fn tp_price(&self, avg_price: f64) -> f64 {
        let tp = self.config.take_profit_pct / 100.0;
        match self.config.direction {
            GridDirection::Long => avg_price * (1.0 + tp),
            GridDirection::Short => avg_price * (1.0 - tp),
        }
    }

    fn update_avg_price(&mut self, fill_price: f64, fill_qty: f64) {
        match self.avg_entry_price {
            None => {
                self.avg_entry_price = Some(fill_price);
                self.position_size = fill_qty;
            }
            Some(avg) => {
                let total_value = avg * self.position_size + fill_price * fill_qty;
                self.position_size += fill_qty;
                self.avg_entry_price = Some(total_value / self.position_size);
            }
        }
    }

    fn reset_cycle(&mut self) {
        self.grid.clear();
        self.base_price = None;
        self.avg_entry_price = None;
        self.position_size = 0.0;
        self.bo_order_id = None;
        self.tp_order_id = None;
        self.tp_needs_update = false;
        self.allow_cycle = true;
        self.state = State::Idle;
    }

    /// Индекс следующего невыставленного SO (или None, если все уже sent).
    fn next_unsent_so_index(&self) -> Option<usize> {
        self.grid.iter().position(|l| !l.sent)
    }

    /// Выставить следующий SO (ровно один) и вернуть PlaceOrder-действие.
    fn place_next_so(&mut self, symbol: &str) -> Option<StrategyAction> {
        let i = self.next_unsent_so_index()?;
        let side = self.side();
        let level = &self.grid[i];
        let order = Order::limit(symbol, side, level.price, level.quantity)
            .with_label(&format!("SO{}", i + 1));

        self.grid[i].order_id = Some(order.id);
        self.grid[i].sent = true;

        Some(StrategyAction::PlaceOrder(order))
    }

    /// Переставить TP от текущей средней цены (cancel + place).
    fn replace_tp(&mut self, symbol: &str, actions: &mut Vec<StrategyAction>) {
        let Some(avg) = self.avg_entry_price else {
            return;
        };
        if self.position_size <= 1e-10 {
            return;
        }

        let tp_price = self.tp_price(avg);

        if let Some(old_tp_id) = self.tp_order_id.take() {
            actions.push(StrategyAction::CancelOrder(old_tp_id));
        }

        let tp_order = Order::limit(
            symbol,
            self.close_side(),
            tp_price,
            self.position_size,
        )
        .with_label(&format!("TP +{:.1}%", self.config.take_profit_pct));

        self.tp_order_id = Some(tp_order.id);
        actions.push(StrategyAction::PlaceOrder(tp_order));
        self.tp_needs_update = false;
    }

    fn build_grid(&mut self, base_price: f64, equity: f64) {
        self.grid.clear();

        let mut prev_price = base_price;
        let base_cash = (self.config.base_order_pct / 100.0) * equity;

        for i in 1..=self.config.max_so {
            let dev = (self.config.so_step_pct / 100.0)
                * self.config.so_step_scale.powi(i as i32 - 1);

            let level = match self.config.direction {
                GridDirection::Long => prev_price * (1.0 - dev),
                GridDirection::Short => prev_price * (1.0 + dev),
            };

            let cash = base_cash * self.config.so_volume_scale.powi(i as i32 - 1);
            let qty = cash / level;

            self.grid.push(GridLevel {
                price: level,
                quantity: qty,
                sent: false,
                order_id: None,
                filled: false,
            });

            prev_price = level;
        }
    }

    // ── Методы фильтров ──

    /// Цена OHLC4 для SMA фильтра
    fn ohlc4_price(&self, mp: &MarketPrice) -> f64 {
        (mp.candle.open + mp.candle.high + mp.candle.low + mp.candle.close) / 4.0
    }

    /// Цена BO по последнему прогретому SMA с вертикальным смещением
    fn sma_bo_price(&self) -> Option<f64> {
        if !self.sma_filter.enabled {
            return None;
        }

        self.last_sma_price.map(|sma| sma * (1.0 + self.sma_filter.shift_pct / 100.0))
    }

    /// Разместить или изменить лимитный BO на заданной цене
    fn upsert_bo_limit(
        &mut self,
        actions: &mut Vec<StrategyAction>,
        symbol: &str,
        price: f64,
        equity: f64,
    ) {
        let qty = (self.config.base_order_pct / 100.0) * equity / price;

        if let Some(id) = self.bo_order_id {
            actions.push(StrategyAction::ModifyOrder {
                id,
                price,
                quantity: qty,
            });
        } else {
            let bo = Order::limit(symbol, self.side(), price, qty).with_label("BO");
            self.bo_order_id = Some(bo.id);
            actions.push(StrategyAction::PlaceOrder(bo));
        }
    }

    /// Получить цену для RSI в зависимости от source
    fn rsi_price(&self, mp: &MarketPrice) -> f64 {
        match self.rsi_filter.source {
            RsiSource::Close => mp.candle.close,
            RsiSource::Ohlc4 => {
                (mp.candle.open + mp.candle.high + mp.candle.low + mp.candle.close) / 4.0
            }
        }
    }

    /// Проверить условие RSI для открытия BO
    /// Возвращает true если BO разрешён (или фильтр выключен)
    fn rsi_allows_bo(&self) -> bool {
        if !self.rsi_filter.enabled {
            return true;
        }
        match self.last_rsi {
            None => false, // RSI ещё не прогрет — не открываем
            Some(rsi) => match self.config.direction {
                GridDirection::Long => rsi < self.rsi_filter.long_threshold,
                GridDirection::Short => rsi > self.rsi_filter.short_threshold,
            },
        }
    }

    /// Проверить памп по истории свечей в момент закрытия TP.
    /// Смотрим назад на pump_window_hours*60 свечей, берём max(High)-min(Low).
    /// Возвращает true если памп выше порога (и фильтр включён).
    fn pump_detected_at_tp_close(&self) -> bool {
        if !self.pump_filter.enabled {
            return false;
        }
        let buf_len = self.candle_history.buffer.len();
        let pct = self.candle_history.pump_pct();
        let detected = pct >= self.pump_filter.pump_threshold_pct;
        // Логируем ВСЕГДА — критично для отладки
        tracing::info!(
            "GridBot Filters: памп при TP — {:.2}% (порог {:.1}%, свечей в окне: {}), пауза: {}",
            pct, self.pump_filter.pump_threshold_pct, buf_len, detected
        );
        detected
    }

    /// Проверить истекла ли пауза после пампа.
    ///
    /// Bybit timestamps в миллисекундах — умножаем на 1000.
    fn pause_elapsed(&self, current_ts: i64) -> bool {
        match self.pump_tp_close_ts {
            None => true,
            Some(close_ts) => {
                // pause_hours * 3600 секунд * 1000 = миллисекунды
                let pause_ms = (self.pump_filter.pause_hours as i64) * 3600 * 1000;
                current_ts >= close_ts + pause_ms
            }
        }
    }
}

// ─────────────────────────────────────────────
// Strategy trait
// ─────────────────────────────────────────────

impl Strategy for GridBotFilterStrategy {
    fn name(&self) -> &str {
        "GridBot FSM v3 + Filters"
    }

    fn on_candle(&mut self, mp: &MarketPrice, account: &Account) -> Vec<StrategyAction> {
        let mut actions: Vec<StrategyAction> = Vec::new();

        // ── Обновляем RSI (каждую свечу независимо от состояния FSM) ──
        if self.rsi_filter.enabled {
            let price = self.rsi_price(mp);
            self.last_rsi = self.rsi_calc.update(price);
        }

        // ── Обновляем SMA OHLC4 (каждую свечу, если фильтр включён) ──
        if self.sma_filter.enabled {
            let price = self.ohlc4_price(mp);
            self.last_sma_price = self.sma_calc.update(price);
        }

        // ── Пополняем историю свечей для памп фильтра (каждую свечу) ──
        // Проверка пампа происходит НЕ здесь, а в момент закрытия TP
        if self.pump_filter.enabled {
            self.candle_history.push(mp.candle.high, mp.candle.low);
        }

        // ── Синхронизируем позицию с Account (идентично gridbot.rs) ──
        self.position_size = account
            .position(&mp.symbol)
            .map(|p| p.size)
            .unwrap_or(0.0);
        if self.position_size > 1e-10 {
            self.avg_entry_price = account
                .position(&mp.symbol)
                .map(|p| p.avg_entry_price);
        } else {
            self.avg_entry_price = None;
        }

        let in_position = self.position_size > 1e-10;
        let current_price = mp.candle.close;
        let equity = account.equity_at_price(&mp.symbol, current_price);
        let current_ts = mp.timestamp;

        // ══════════════════════════════════════════════
        // ПАМП ФИЛЬТР — обработка паузы
        // Проверка пампа происходит только в момент закрытия TP (в блоке CANCEL SO ниже)
        // Здесь только обслуживаем состояния паузы
        // ══════════════════════════════════════════════

        // ── PUMP_PAUSED: пауза ──
        if self.state == State::PumpPaused {
            if self.pause_elapsed(current_ts) {
                if self.rsi_filter.enabled {
                    tracing::info!("GridBot Filters: пауза истекла, ждём RSI условия");
                    self.state = State::PumpWaitRsi;
                } else {
                    tracing::info!("GridBot Filters: пауза истекла, возобновляем торговлю");
                    self.pump_tp_close_ts = None;
                    self.state = State::Idle;
                    self.allow_cycle = true;
                }
            }
            self.was_in_position = in_position;
            return actions;
        }

        // ── PUMP_WAIT_RSI: ждём RSI условия ──
        if self.state == State::PumpWaitRsi {
            if self.rsi_allows_bo() {
                tracing::info!(
                    "GridBot Filters: RSI={:.1} условие выполнено, возобновляем торговлю",
                    self.last_rsi.unwrap_or(0.0)
                );
                self.pump_tp_close_ts = None;
                self.state = State::Idle;
                self.allow_cycle = true;
            }
            self.was_in_position = in_position;
            return actions;
        }

        // ══════════════════════════════════════════════
        // ОРИГИНАЛЬНЫЙ FSM (не изменён, кроме двух точек)
        // ══════════════════════════════════════════════

        // ── IDLE ──────────────────────────────────────────────────────────
        // ИЗМЕНЕНИЕ 1: добавлена проверка rsi_allows_bo()
        if self.state == State::Idle && self.allow_cycle {
            if self.rsi_allows_bo() {
                let bo_price = self.sma_bo_price().unwrap_or(current_price);
                let qty = (self.config.base_order_pct / 100.0) * equity / bo_price;

                if self.sma_filter.enabled && self.last_sma_price.is_none() {
                    tracing::debug!(
                        "GridBot Filters: SMA length={} ещё не прогрет, BO не выставлен",
                        self.sma_filter.length
                    );
                } else {
                    let bo = Order::limit(&mp.symbol, self.side(), bo_price, qty)
                        .with_label("BO");

                    self.bo_order_id = Some(bo.id);
                    actions.push(StrategyAction::PlaceOrder(bo));

                    self.allow_cycle = false;
                    self.state = State::WaitPosition;
                }

                if self.rsi_filter.enabled {
                    tracing::debug!(
                        "GridBot Filters: RSI={:.1} < {:.1}, BO разрешён",
                        self.last_rsi.unwrap_or(0.0),
                        self.rsi_filter.long_threshold
                    );
                }
            } else {
                tracing::debug!(
                    "GridBot Filters: RSI={:.1} не удовлетворяет условию, BO заблокирован",
                    self.last_rsi.unwrap_or(0.0)
                );
            }
        }

        // ── WAIT POSITION ─────────────────────────────────────────────────
        else if self.state == State::WaitPosition {
            if in_position {
                if let Some(bp) = self.avg_entry_price {
                    self.bo_order_id = None;
                    self.base_price = Some(bp);
                    self.build_grid(bp, equity);
                    self.state = State::BuildGrid;
                }
            } else if let Some(bo_price) = self.sma_bo_price() {
                let symbol = mp.symbol.clone();
                self.upsert_bo_limit(&mut actions, &symbol, bo_price, equity);
            }
        }

        // ── BUILD GRID → PLACE SO ─────────────────────────────────────────
        if self.state == State::BuildGrid {
            self.state = State::PlaceSo;
        }

        // ── PLACE SO ──────────────────────────────────────────────────────
        // Выставляем только первый SO (SO1). Остальные — по одному в on_fill
        // после исполнения предыдущего.
        if self.state == State::PlaceSo {
            if let Some(action) = self.place_next_so(&mp.symbol) {
                actions.push(action);
            }
            // TP от средней после BO — один раз при входе в Active
            self.tp_needs_update = true;
            self.state = State::Active;
        }

        // ── ACTIVE ────────────────────────────────────────────────────────
        // TP переставляем только когда изменилась средняя (BO/SO fill),
        // а не на каждой свече.
        if self.state == State::Active && in_position && self.tp_needs_update {
            self.replace_tp(&mp.symbol, &mut actions);
        }

        // ── ACTIVE → WAIT_CLOSE ───────────────────────────────────────────
        if self.state == State::Active && self.was_in_position && !in_position {
            self.state = State::WaitClose;
        }

        // ── WAIT CLOSE ────────────────────────────────────────────────────
        if self.state == State::WaitClose && !in_position {
            self.state = State::CancelSo;
        }

        // ── CANCEL SO ─────────────────────────────────────────────────────
        if self.state == State::CancelSo {
            for level in self.grid.iter() {
                if level.sent && !level.filled {
                    if let Some(id) = level.order_id {
                        actions.push(StrategyAction::CancelOrder(id));
                    }
                }
            }

            self.cycle_count += 1;
            tracing::info!(
                "GridBot Filters: цикл {} завершён, equity = {:.2}",
                self.cycle_count,
                equity
            );

            // ИЗМЕНЕНИЕ 3: в момент закрытия цикла (TP сработал) — проверяем памп.
            // Смотрим назад на pump_window_hours*60 свечей из истории.
            // Если памп выше порога — уходим на паузу.
            let pump_exit = self.pump_detected_at_tp_close();
            if pump_exit {
                self.pump_tp_close_ts = Some(current_ts);
            }

            self.reset_cycle();

            if pump_exit {
                self.allow_cycle = false;
                self.state = State::PumpPaused;
                tracing::info!(
                    "GridBot Filters: памп зафиксирован при закрытии TP, переход в PUMP_PAUSED на {} ч",
                    self.pump_filter.pause_hours
                );
            }
        }

        // ── FAILSAFE (идентично gridbot.rs) ──────────────────────────────
        if matches!(self.state, State::WaitPosition | State::BuildGrid | State::PlaceSo)
            && self.was_in_position
            && !in_position
        {
            tracing::warn!(
                "GridBot Filters: failsafe — позиция закрылась в состоянии {:?}",
                self.state
            );
            for level in self.grid.iter() {
                if let Some(id) = level.order_id {
                    actions.push(StrategyAction::CancelOrder(id));
                }
            }
            self.reset_cycle();
        }

        self.was_in_position = in_position;
        actions
    }

    fn on_fill(&mut self, fill: &Fill, _account: &Account) -> Vec<StrategyAction> {
        let label = fill.label.as_deref().unwrap_or("");
        let mut actions: Vec<StrategyAction> = Vec::new();

        if label == "BO" || label.starts_with("SO") {
            self.update_avg_price(fill.fill_price, fill.quantity);
            self.tp_needs_update = true;

            if label == "BO" {
                self.bo_order_id = None;
            }

            if label.starts_with("SO") {
                for level in self.grid.iter_mut() {
                    if level.order_id == Some(fill.order_id) {
                        level.filled = true;
                        break;
                    }
                }

                // Следующий SO — только после fill предыдущего
                if let Some(action) = self.place_next_so(&fill.symbol) {
                    actions.push(action);
                }

                // Средняя изменилась → сразу переставляем TP (каскад на той же свече)
                self.replace_tp(&fill.symbol, &mut actions);
            }
            // После BO: SO1 + TP выставит on_candle (PlaceSo → Active)
        } else if label.starts_with("TP") {
            // TP исполнился — отменяем все неисполненные SO сразу (как реальный бот).
            for level in self.grid.iter() {
                if level.sent && !level.filled {
                    if let Some(id) = level.order_id {
                        actions.push(StrategyAction::CancelOrder(id));
                    }
                }
            }

            self.position_size = (self.position_size - fill.quantity).max(0.0);
            if self.position_size < 1e-10 {
                self.avg_entry_price = None;
                self.tp_order_id = None;
                self.tp_needs_update = false;
            }
        }

        actions
    }
}

// ─────────────────────────────────────────────
// Тесты
// ─────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Account, Candle, GridBotConfig, GridDirection, MarketPrice, OrderType};

    fn default_config() -> GridBotConfig {
        GridBotConfig {
            direction: GridDirection::Long,
            base_order_pct: 2.0,
            take_profit_pct: 1.0,
            max_so: 3,
            so_step_pct: 1.0,
            so_volume_scale: 1.3,
            so_step_scale: 1.1,
        }
    }

    fn make_mp(price: f64, ts: i64) -> MarketPrice {
        MarketPrice {
            symbol: "BTCUSDT".into(),
            timestamp: ts,
            candle: Candle {
                symbol: "BTCUSDT".into(),
                open_time: ts,
                open: price,
                high: price + 100.0,
                low: price - 100.0,
                close: price,
                volume: 1.0,
            },
        }
    }

    fn make_mp_hl(price: f64, high: f64, low: f64, ts: i64) -> MarketPrice {
        MarketPrice {
            symbol: "BTCUSDT".into(),
            timestamp: ts,
            candle: Candle {
                symbol: "BTCUSDT".into(),
                open_time: ts,
                open: price,
                high,
                low,
                close: price,
                volume: 1.0,
            },
        }
    }

    // ── Тест 1: без фильтров = идентично оригинальному gridbot.rs ──

    #[test]
    fn test_no_filters_places_bo_immediately() {
        let mut strategy = GridBotFilterStrategy::new(
            default_config(),
            RsiFilter { enabled: false, ..Default::default() },
            PumpFilter { enabled: false, ..Default::default() },
            SmaFilter { enabled: false, ..Default::default() },
        );
        let account = Account::new(10_000.0);
        let actions = strategy.on_candle(&make_mp(50_000.0, 1), &account);

        // Без фильтров — поведение идентично gridbot.rs
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            StrategyAction::PlaceOrder(o) => {
                assert_eq!(o.label.as_deref(), Some("BO"));
                assert_eq!(o.order_type, OrderType::Limit);
            }
            _ => panic!("Ожидался PlaceOrder BO"),
        }
        assert_eq!(strategy.state, State::WaitPosition);
    }

    #[test]
    fn test_sma_filter_waits_for_warmup_then_modifies_bo() {
        let mut strategy = GridBotFilterStrategy::new(
            default_config(),
            RsiFilter { enabled: false, ..Default::default() },
            PumpFilter { enabled: false, ..Default::default() },
            SmaFilter {
                enabled: true,
                length: 3,
                shift_pct: -1.0,
            },
        );
        let account = Account::new(10_000.0);

        assert!(strategy.on_candle(&make_mp(100.0, 60), &account).is_empty());
        assert!(strategy.on_candle(&make_mp(110.0, 120), &account).is_empty());

        let actions = strategy.on_candle(&make_mp(120.0, 180), &account);
        assert_eq!(actions.len(), 1);
        let bo_id = match &actions[0] {
            StrategyAction::PlaceOrder(o) => {
                assert_eq!(o.label.as_deref(), Some("BO"));
                assert!((o.price.unwrap() - 108.9).abs() < 1e-9);
                o.id
            }
            _ => panic!("Ожидался PlaceOrder BO"),
        };

        let actions = strategy.on_candle(&make_mp(130.0, 240), &account);
        assert_eq!(actions.len(), 1);
        match &actions[0] {
            StrategyAction::ModifyOrder { id, price, quantity } => {
                assert_eq!(*id, bo_id);
                assert!((*price - 118.8).abs() < 1e-9);
                assert!(*quantity > 0.0);
            }
            _ => panic!("Ожидался ModifyOrder BO"),
        }
    }

    // ── Тест 2: RSI фильтр блокирует BO когда RSI выше порога ──

    #[test]
    fn test_rsi_filter_blocks_bo_when_rsi_high() {
        let mut strategy = GridBotFilterStrategy::new(
            default_config(),
            RsiFilter {
                enabled: true,
                length: 3,
                long_threshold: 30.0,
                ..Default::default()
            },
            PumpFilter { enabled: false, ..Default::default() },
            SmaFilter { enabled: false, ..Default::default() },
        );
        let account = Account::new(10_000.0);

        // Подаём 4 свечи роста (RSI будет высоким)
        // ts в секундах, шаг 60 секунд = 1 минута
        let prices = [100.0, 110.0, 120.0, 130.0, 140.0];
        let mut last_actions = vec![];
        for (i, &p) in prices.iter().enumerate() {
            last_actions = strategy.on_candle(&make_mp(p, (i as i64 + 1) * 60), &account);
        }

        // После роста RSI > 30 — BO должен быть заблокирован
        let has_bo = last_actions.iter().any(|a| matches!(a, StrategyAction::PlaceOrder(o) if o.label.as_deref() == Some("BO")));
        assert!(!has_bo, "BO не должен открываться когда RSI высокий");
        assert_eq!(strategy.state, State::Idle);
    }

    // ── Тест 3: RSI фильтр разрешает BO когда RSI ниже порога ──

    #[test]
    fn test_rsi_filter_allows_bo_when_rsi_low() {
        let mut strategy = GridBotFilterStrategy::new(
            default_config(),
            RsiFilter {
                enabled: true,
                length: 3,
                long_threshold: 40.0, // Высокий порог чтобы точно пройти
                ..Default::default()
            },
            PumpFilter { enabled: false, ..Default::default() },
            SmaFilter { enabled: false, ..Default::default() },
        );
        let account = Account::new(10_000.0);

        // Подаём 4 свечи падения (RSI будет низким)
        let prices = [140.0, 130.0, 120.0, 110.0, 100.0];
        for (i, &p) in prices.iter().enumerate() {
            strategy.on_candle(&make_mp(p, (i as i64 + 1) * 60), &account);
        }

        // После падения RSI < 40 — BO должен быть размещён (состояние WaitPosition)
        assert_eq!(strategy.state, State::WaitPosition, "BO должен открываться когда RSI низкий");
    }

    // ── Тест 4: RSI калькулятор ──

    #[test]
    fn test_rsi_calc_basic() {
        let mut calc = RsiCalc::new(3);

        // Первые 3 цены — RSI ещё не готов
        assert!(calc.update(44.0).is_none());
        assert!(calc.update(44.0).is_none());
        assert!(calc.update(44.0).is_none());

        // 4-я цена — RSI готов
        let rsi = calc.update(46.0);
        assert!(rsi.is_some());
        let rsi_val = rsi.unwrap();
        assert!(rsi_val > 50.0, "После роста RSI должен быть выше 50, получили {}", rsi_val);
    }

    #[test]
    fn test_rsi_all_gains_returns_100() {
        let mut calc = RsiCalc::new(3);
        // 4 цены роста подряд
        calc.update(10.0);
        calc.update(20.0);
        calc.update(30.0);
        let rsi = calc.update(40.0).unwrap();
        assert!((rsi - 100.0).abs() < 0.01, "При всех gains RSI должен быть 100, получили {}", rsi);
    }

    // ── Тест 5: CandleHistory считает памп корректно ──

    #[test]
    fn test_candle_history_detects_pump() {
        let mut history = CandleHistory::new(3);
        history.push(100.0, 95.0);
        history.push(105.0, 98.0);
        history.push(150.0, 95.0);
        // max_high=150, min_low=95 → (150-95)/95*100 = 57.9%
        let pct = history.pump_pct();
        assert!(pct > 50.0, "Памп должен быть обнаружен, получили {:.1}%", pct);
    }

    #[test]
    fn test_candle_history_no_pump() {
        let mut history = CandleHistory::new(3);
        history.push(100.0, 95.0);
        history.push(101.0, 96.0);
        history.push(102.0, 97.0);
        // max_high=102, min_low=95 → 7.4%
        let pct = history.pump_pct();
        assert!(pct < 10.0, "Памп не должен быть обнаружен, получили {:.1}%", pct);
    }

    #[test]
    fn test_candle_history_slides_correctly() {
        // Окно 2 свечи — старые вытесняются
        let mut history = CandleHistory::new(2);
        history.push(200.0, 100.0); // памп-свеча
        history.push(105.0, 103.0);
        history.push(106.0, 104.0); // памп-свеча вышла из окна
        // Теперь в окне: [105/103, 106/104] → 2.9%
        let pct = history.pump_pct();
        assert!(pct < 10.0, "После выхода памп-свечи из окна памп не должен фиксироваться, получили {:.1}%", pct);
    }

    // ── Тест 6: памп фильтр переходит в PumpPaused при закрытии TP ──

    #[test]
    fn test_pump_filter_activates_pause_at_tp_close() {
        let pump_filter = PumpFilter {
            enabled: true,
            pump_window_hours: 1, // 60 минут = 60 свечей
            pump_threshold_pct: 30.0,
            pause_hours: 24,
        };
        let mut strategy = GridBotFilterStrategy::new(
            default_config(),
            RsiFilter { enabled: false, ..Default::default() },
            pump_filter,
            SmaFilter { enabled: false, ..Default::default() },
        );

        // Заполняем историю свечами с пампом
        // high=40000, low=29000 → (40000-29000)/29000 = 37.9% — выше порога 30%
        for i in 0..60usize {
            strategy.candle_history.push(40_000.0, 29_000.0);
            let _ = i;
        }

        // Симулируем вход в CancelSo (TP исполнился, позиция закрыта)
        strategy.state = State::CancelSo;
        strategy.allow_cycle = false;
        strategy.was_in_position = false;

        let account = Account::new(10_000.0);
        let mp = make_mp(35_000.0, 60 * 60);
        strategy.on_candle(&mp, &account);

        assert_eq!(
            strategy.state,
            State::PumpPaused,
            "При пампе в истории стратегия должна уйти в PumpPaused"
        );
        assert!(strategy.pump_tp_close_ts.is_some(), "pump_tp_close_ts должен быть установлен");
    }

    // ── Тест 7: без пампа в истории — нет паузы ──

    #[test]
    fn test_pump_filter_no_pause_without_pump() {
        let pump_filter = PumpFilter {
            enabled: true,
            pump_window_hours: 1,
            pump_threshold_pct: 30.0,
            pause_hours: 24,
        };
        let mut strategy = GridBotFilterStrategy::new(
            default_config(),
            RsiFilter { enabled: false, ..Default::default() },
            pump_filter,
            SmaFilter { enabled: false, ..Default::default() },
        );

        // История с маленькими колебаниями — не памп
        for _ in 0..60usize {
            strategy.candle_history.push(30_100.0, 29_900.0); // 0.67%
        }

        strategy.state = State::CancelSo;
        strategy.allow_cycle = false;
        strategy.was_in_position = false;

        let account = Account::new(10_000.0);
        let mp = make_mp(30_000.0, 60 * 60);
        strategy.on_candle(&mp, &account);

        assert_eq!(
            strategy.state,
            State::Idle,
            "Без пампа стратегия должна вернуться в Idle"
        );
        assert!(strategy.pump_tp_close_ts.is_none(), "pump_tp_close_ts не должен быть установлен");
    }

    fn strategy_no_filters() -> GridBotFilterStrategy {
        GridBotFilterStrategy::new(
            default_config(),
            RsiFilter { enabled: false, ..Default::default() },
            PumpFilter { enabled: false, ..Default::default() },
            SmaFilter { enabled: false, ..Default::default() },
        )
    }

    /// После BO в PlaceSo выставляется только SO1, не все max_so сразу.
    #[test]
    fn test_place_so_only_first() {
        let mut strategy = strategy_no_filters();
        strategy.build_grid(50_000.0, 10_000.0);
        strategy.avg_entry_price = Some(50_000.0);
        strategy.position_size = 0.004;
        strategy.base_price = Some(50_000.0);
        strategy.state = State::PlaceSo;
        strategy.allow_cycle = false;
        strategy.was_in_position = true;

        let mut account = Account::new(10_000.0);
        account.positions.insert(
            "BTCUSDT".into(),
            crate::types::Position {
                symbol: "BTCUSDT".into(),
                side: Side::Buy,
                size: 0.004,
                avg_entry_price: 50_000.0,
                unrealized_pnl: 0.0,
                realized_pnl: 0.0,
                initial_margin: 0.0,
            },
        );

        let actions = strategy.on_candle(&make_mp(50_000.0, 1), &account);

        let so_orders: Vec<_> = actions
            .iter()
            .filter_map(|a| match a {
                StrategyAction::PlaceOrder(o)
                    if o.label.as_deref().unwrap_or("").starts_with("SO") =>
                {
                    Some(o.label.as_deref().unwrap())
                }
                _ => None,
            })
            .collect();

        assert_eq!(so_orders, vec!["SO1"], "должен выставиться только SO1");
        assert!(strategy.grid[0].sent);
        assert!(!strategy.grid[1].sent);
        assert!(!strategy.grid[2].sent);
        assert_eq!(strategy.state, State::Active);

        let has_tp = actions.iter().any(|a| {
            matches!(a, StrategyAction::PlaceOrder(o) if o.label.as_deref().unwrap_or("").starts_with("TP"))
        });
        assert!(has_tp, "после BO/SO1 должен появиться TP");
    }

    /// После fill SO1 выставляется SO2 и переставляется TP.
    #[test]
    fn test_so_fill_places_next_and_replaces_tp() {
        let mut strategy = strategy_no_filters();
        strategy.build_grid(50_000.0, 10_000.0);
        strategy.avg_entry_price = Some(50_000.0);
        strategy.position_size = 0.004;
        strategy.state = State::Active;

        let so1_id = Uuid::new_v4();
        strategy.grid[0].sent = true;
        strategy.grid[0].order_id = Some(so1_id);
        strategy.tp_order_id = Some(Uuid::new_v4());

        let fill = Fill {
            order_id: so1_id,
            symbol: "BTCUSDT".into(),
            side: Side::Buy,
            fill_price: 49_500.0,
            quantity: strategy.grid[0].quantity,
            commission: 0.0,
            filled_at: 1,
            label: Some("SO1".into()),
        };

        let actions = strategy.on_fill(&fill, &Account::new(10_000.0));

        assert!(strategy.grid[0].filled);
        assert!(strategy.grid[1].sent, "после SO1 должен выставиться SO2");
        assert!(!strategy.grid[2].sent, "SO3 ещё не должен быть выставлен");

        let labels: Vec<_> = actions
            .iter()
            .filter_map(|a| match a {
                StrategyAction::PlaceOrder(o) => o.label.as_deref(),
                _ => None,
            })
            .collect();

        assert!(labels.iter().any(|l| *l == "SO2"), "ожидался PlaceOrder SO2: {:?}", labels);
        assert!(
            labels.iter().any(|l| l.starts_with("TP")),
            "ожидался новый TP после SO: {:?}",
            labels
        );
        assert!(
            actions.iter().any(|a| matches!(a, StrategyAction::CancelOrder(_))),
            "старый TP должен быть отменён"
        );
    }

    /// В Active без tp_needs_update TP не переставляется на каждой свече.
    #[test]
    fn test_tp_not_replaced_every_candle() {
        let mut strategy = strategy_no_filters();
        strategy.build_grid(50_000.0, 10_000.0);
        strategy.avg_entry_price = Some(50_000.0);
        strategy.position_size = 0.004;
        strategy.state = State::Active;
        strategy.was_in_position = true;
        strategy.tp_needs_update = false;
        strategy.tp_order_id = Some(Uuid::new_v4());
        strategy.grid[0].sent = true;

        let mut account = Account::new(10_000.0);
        account.positions.insert(
            "BTCUSDT".into(),
            crate::types::Position {
                symbol: "BTCUSDT".into(),
                side: Side::Buy,
                size: 0.004,
                avg_entry_price: 50_000.0,
                unrealized_pnl: 0.0,
                realized_pnl: 0.0,
                initial_margin: 0.0,
            },
        );

        let actions = strategy.on_candle(&make_mp(50_100.0, 2), &account);
        assert!(
            actions.is_empty(),
            "без изменения средней TP не должен переставляться: {:?}",
            actions
        );
    }
}
