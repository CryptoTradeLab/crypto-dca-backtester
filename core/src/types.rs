//! # types.rs — единый источник истины для всех типов проекта
//!
//! ПРАВИЛО: все структуры данных определяются ЗДЕСЬ.
//! Модули импортируют типы отсюда, не определяют свои.
//! ИИ-агент: при работе над любым модулем читай этот файл первым.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

// ─────────────────────────────────────────────
// РЫНОЧНЫЕ ДАННЫЕ
// ─────────────────────────────────────────────

/// Одна OHLCV свеча. Основная единица данных в системе.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Candle {
    /// Торговая пара, например "BTCUSDT"
    pub symbol: String,
    /// Время открытия свечи (UTC, миллисекунды от эпохи)
    pub open_time: i64,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    /// Объём в базовой валюте (BTC для BTCUSDT)
    pub volume: f64,
}

impl Candle {
    /// Время открытия как DateTime<Utc>
    pub fn open_time_dt(&self) -> DateTime<Utc> {
        DateTime::from_timestamp_millis(self.open_time)
            .expect("invalid timestamp")
    }
}

/// Событие цены — генерируется DataFeed для каждой свечи
#[derive(Debug, Clone)]
pub struct MarketPrice {
    pub symbol: String,
    pub timestamp: i64,
    pub candle: Candle,
}

// ─────────────────────────────────────────────
// ОРДЕРА
// ─────────────────────────────────────────────

/// Сторона сделки
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Buy,
    Sell,
}

impl Side {
    pub fn opposite(&self) -> Side {
        match self {
            Side::Buy => Side::Sell,
            Side::Sell => Side::Buy,
        }
    }
}

/// Тип ордера (MVP: только Limit и Market)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderType {
    /// Исполняется по указанной цене или лучше
    Limit,
    /// Исполняется немедленно по рыночной цене (Open следующей свечи)
    Market,
    // Stop и StopLimit — Этап 2
}

/// Статус ордера
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrderStatus {
    /// Ожидает исполнения в книге ордеров
    Open,
    /// Полностью исполнен
    Filled,
    /// Отменён стратегией или движком
    Cancelled,
}

/// Ордер — команда на совершение сделки
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Order {
    pub id: Uuid,
    pub symbol: String,
    pub side: Side,
    pub order_type: OrderType,
    /// Цена (None для Market-ордеров)
    pub price: Option<f64>,
    /// Количество в базовой валюте (BTC для BTCUSDT)
    pub quantity: f64,
    pub status: OrderStatus,
    /// Когда ордер был создан (timestamp свечи)
    pub created_at: i64,
    /// Метка стратегии — для отображения на графике
    /// Например: "DCA_BUY_1", "DCA_BUY_2"
    pub label: Option<String>,
}

impl Order {
    /// Создать лимитный ордер
    pub fn limit(symbol: &str, side: Side, price: f64, quantity: f64) -> Self {
        Order {
            id: Uuid::new_v4(),
            symbol: symbol.to_string(),
            side,
            order_type: OrderType::Limit,
            price: Some(price),
            quantity,
            status: OrderStatus::Open,
            created_at: 0,
            label: None,
        }
    }

    /// Создать маркет-ордер
    pub fn market(symbol: &str, side: Side, quantity: f64) -> Self {
        Order {
            id: Uuid::new_v4(),
            symbol: symbol.to_string(),
            side,
            order_type: OrderType::Market,
            price: None,
            quantity,
            status: OrderStatus::Open,
            created_at: 0,
            label: None,
        }
    }

    /// Установить метку для отображения на графике
    pub fn with_label(mut self, label: &str) -> Self {
        self.label = Some(label.to_string());
        self
    }
}

/// Факт исполнения ордера
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fill {
    pub order_id: Uuid,
    pub symbol: String,
    pub side: Side,
    /// Цена фактического исполнения
    pub fill_price: f64,
    pub quantity: f64,
    /// Комиссия в USDT
    pub commission: f64,
    /// Timestamp свечи на которой исполнился ордер
    pub filled_at: i64,
    /// Метка для отображения на графике (копируется из Order)
    pub label: Option<String>,
}

// ─────────────────────────────────────────────
// ПОРТФЕЛЬ
// ─────────────────────────────────────────────

/// Открытая позиция по одной паре
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Position {
    pub symbol: String,
    pub side: Side,
    /// Размер позиции в базовой валюте
    pub size: f64,
    /// Средняя цена входа
    pub avg_entry_price: f64,
    /// Текущая нереализованная прибыль/убыток в USDT
    pub unrealized_pnl: f64,
    /// Суммарная реализованная прибыль/убыток по этой позиции
    pub realized_pnl: f64,
    /// Заблокированная начальная маржа (notional / leverage)
    #[serde(default)]
    pub initial_margin: f64,
}

impl Position {
    /// Пересчитать unrealized_pnl по текущей цене
    pub fn update_pnl(&mut self, current_price: f64) {
        self.unrealized_pnl = match self.side {
            Side::Buy => (current_price - self.avg_entry_price) * self.size,
            Side::Sell => (self.avg_entry_price - current_price) * self.size,
        };
    }

    /// Позиция пустая?
    pub fn is_empty(&self) -> bool {
        self.size < 1e-10
    }
}

/// Состояние счёта (упрощённое для MVP — без полного UTA)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    /// Свободный баланс в USDT
    pub balance: f64,
    /// Суммарная реализованная прибыль/убыток с начала бэктеста
    pub total_realized_pnl: f64,
    /// Суммарные уплаченные комиссии
    pub total_commission: f64,
    /// Открытые позиции (символ → позиция)
    pub positions: std::collections::HashMap<String, Position>,
}

impl Account {
    pub fn new(initial_balance: f64) -> Self {
        Account {
            balance: initial_balance,
            total_realized_pnl: 0.0,
            total_commission: 0.0,
            positions: std::collections::HashMap::new(),
        }
    }

    /// Total equity = wallet + locked margin + unrealized PnL (модель фьючерсов).
    pub fn equity_at_price(&self, symbol: &str, mark: f64) -> f64 {
        let mut equity = self.balance;
        for (sym, pos) in &self.positions {
            if pos.is_empty() {
                continue;
            }
            equity += pos.initial_margin;
            let m = if sym == symbol {
                mark
            } else {
                pos.avg_entry_price
            };
            match pos.side {
                Side::Buy => equity += (m - pos.avg_entry_price) * pos.size,
                Side::Sell => equity += (pos.avg_entry_price - m) * pos.size,
            }
        }
        equity
    }

    /// Total equity без mark (unrealized = 0, только wallet + margin).
    pub fn equity(&self) -> f64 {
        let mut equity = self.balance;
        for pos in self.positions.values() {
            if pos.is_empty() {
                continue;
            }
            equity += pos.initial_margin;
        }
        equity
    }

    /// Получить позицию по символу (или None)
    pub fn position(&self, symbol: &str) -> Option<&Position> {
        self.positions.get(symbol)
    }

    /// Получить или создать позицию
    pub fn position_mut(&mut self, symbol: &str, side: Side) -> &mut Position {
        self.positions.entry(symbol.to_string()).or_insert(Position {
            symbol: symbol.to_string(),
            side,
            size: 0.0,
            avg_entry_price: 0.0,
            unrealized_pnl: 0.0,
            realized_pnl: 0.0,
            initial_margin: 0.0,
        })
    }
}

// ─────────────────────────────────────────────
// РЕЗУЛЬТАТЫ БЭКТЕСТА
// ─────────────────────────────────────────────

/// Одна точка на графике эквити
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EquityPoint {
    pub timestamp: i64,
    pub equity: f64,
    /// Просадка в % от пикового значения эквити
    pub drawdown_pct: f64,
    /// Загрузка депозита: cost basis / equity на старте цикла × 100
    #[serde(default)]
    pub exposure_pct: f64,
}

/// Сделка для отображения на графике свечей
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeMarker {
    pub timestamp: i64,
    pub price: f64,
    pub side: Side,
    pub quantity: f64,
    pub label: Option<String>,
}

/// Итоговые метрики прогона
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestMetrics {
    // Доходность
    pub total_return_pct: f64,
    pub total_realized_pnl: f64,
    pub total_commission: f64,
    /// Суммарный фандинг за прогон (отрицательный = уплачено)
    pub total_funding: f64,

    // Риск
    pub max_drawdown_pct: f64,
    /// Максимальная длительность просадки (peak → восстановление), мс.
    /// Считаются только завершённые восстановления.
    #[serde(default)]
    pub max_dd_duration_ms: i64,
    pub sharpe_ratio: f64,
    pub sortino_ratio: f64,

    // Сделки
    pub total_trades: usize,
    pub winning_trades: usize,
    pub losing_trades: usize,
    pub win_rate_pct: f64,
    pub profit_factor: f64,
    pub avg_win_usdt: f64,
    pub avg_loss_usdt: f64,
    /// Средняя длительность закрытого цикла (BO → TP), минуты
    pub avg_trade_duration_min: f64,
    /// Максимальная длительность закрытого цикла, минуты
    pub max_trade_duration_min: f64,

    // Период
    pub start_time: i64,
    pub end_time: i64,
    pub initial_balance: f64,
    pub final_equity: f64,
}

/// Полный результат одного прогона бэктеста
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestResult {
    pub metrics: BacktestMetrics,
    /// Кривая эквити (каждая точка = одна свеча)
    pub equity_curve: Vec<EquityPoint>,
    /// Все сделки для отображения на графике
    pub trade_markers: Vec<TradeMarker>,
    /// Все исполненные ордера (полная история)
    pub fills: Vec<Fill>,
    /// Прогон прерван из-за превышения max_drawdown_limit
    #[serde(default)]
    pub aborted_by_drawdown: bool,
    /// Счёт ликвидирован в ходе прогона
    #[serde(default)]
    pub liquidated: bool,
    /// Диагностика источника данных (только для отладки производительности):
    /// "memory" — стор взят из кэша графика (без чтения диска),
    /// "disk" — стор загружен с диска.
    #[serde(default)]
    pub debug_data_source: String,
    /// Диагностика: сколько свечей было в загруженном сторе (до отрезания
    /// по диапазону бэктеста). Позволяет отличить загрузку всего символа
    /// от загрузки только диапазона.
    #[serde(default)]
    pub debug_store_candles: usize,
    /// Диагностика: сколько свечей попало в диапазон бэктеста (реально считалось).
    #[serde(default)]
    pub debug_range_candles: usize,
    /// Помесячная доходность (в %), рассчитана по ПОЛНОЙ кривой эквити.
    /// Передаётся отдельно, т.к. equity_curve сжимается для UI и непригодна
    /// для посчёта помесячно (теряет границы месяцев).
    #[serde(default)]
    pub monthly_returns: Vec<MonthlyReturnYear>,
}

/// Помесячная доходность за один год (в % целыми числами).
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct MonthlyReturnYear {
    pub year: i32,
    /// 12 значений: доходность месяца в % (1 знак после запятой) или `None`,
    /// если в этом месяце нет точек эквити.
    pub months: Vec<Option<f64>>,
    /// Итог за год в % (1 знак после запятой) или `None`.
    pub year_total: Option<f64>,
}

// ─────────────────────────────────────────────
// ПАРАМЕТРЫ ЗАПУСКА
// ─────────────────────────────────────────────

fn default_commission_pct() -> f64 {
    0.1
}

fn default_leverage() -> f64 {
    10.0
}

/// Параметры одного прогона бэктеста
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestConfig {
    #[serde(default)]
    pub exchange: crate::data::Exchange,
    pub symbol: String,
    pub initial_balance: f64,
    /// Комиссия в % от объёма сделки (например 0.1 = 0.1%)
    #[serde(default = "default_commission_pct")]
    pub commission_pct: f64,
    /// Кредитное плечо (1 = без плеча, 10 = 10× как на фьючах TV)
    #[serde(default = "default_leverage")]
    pub leverage: f64,
    /// Начало периода (timestamp ms)
    pub start_time: i64,
    /// Конец периода (timestamp ms)
    pub end_time: i64,
    /// Параметры стратегии (зависят от типа)
    pub strategy: StrategyConfig,
    /// Вариант GridBot: оригинал или с фильтрами
    #[serde(default)]
    pub strategy_type: StrategyType,
    /// Настройки RSI фильтра (для GridBotWithFilters)
    #[serde(default)]
    pub rsi_filter: RsiFilterConfig,
    /// Настройки памп фильтра (для GridBotWithFilters)
    #[serde(default)]
    pub pump_filter: PumpFilterConfig,
    /// Настройки SMA фильтра (для GridBotWithFilters)
    #[serde(default)]
    pub sma_filter: SmaFilterConfig,
    /// Таймфрейм прогона для GridBot, в миллисекундах.
    /// None/False означает сырой M1 (поведение по умолчанию).
    /// Позволяет считать GridBot на агрегированных барах (5m/15m/...)
    /// — радикально ускоряет прогон на длинных диапазонах при небольшой
    /// потере точности сигналов фильтров.
    #[serde(default)]
    pub grid_timeframe_ms: Option<i64>,
}

/// Конфигурация стратегии
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum StrategyConfig {
    GridBot(GridBotConfig),
}

/// Параметры Grid Bot стратегии (порт из Pine Script GridBot FSM v3)
///
/// Логика: Base Order → сетка Safety Orders → TP лимитом от средней цены → цикл.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GridBotConfig {
    /// Направление торговли
    pub direction: GridDirection,
    /// Размер Base Order в % от текущего equity (например 2.0 = 2%)
    pub base_order_pct: f64,
    /// Тейк-профит в % от средней цены (например 1.0 = +1%)
    pub take_profit_pct: f64,
    /// Максимальное количество Safety Orders (0 = только BO)
    pub max_so: usize,
    /// Шаг первого SO в % (например 1.0 = 1% ниже BO для Long)
    pub so_step_pct: f64,
    /// Масштаб объёма SO: каждый следующий SO в N раз больше
    pub so_volume_scale: f64,
    /// Масштаб шага SO: каждый следующий шаг в N раз больше
    pub so_step_scale: f64,
}

/// Направление Grid Bot
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridDirection {
    Long,
    Short,
}

/// Источник цены для RSI
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RsiSource {
    Close,
    Ohlc4,
}

impl Default for RsiSource {
    fn default() -> Self {
        RsiSource::Close
    }
}

/// Конфигурация RSI фильтра
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RsiFilterConfig {
    pub enabled: bool,
    pub length: usize,
    pub source: RsiSource,
    pub long_threshold: f64,
    pub short_threshold: f64,
}

impl Default for RsiFilterConfig {
    fn default() -> Self {
        RsiFilterConfig {
            enabled: false,
            length: 7,
            source: RsiSource::Close,
            long_threshold: 30.0,
            short_threshold: 70.0,
        }
    }
}

/// Конфигурация памп фильтра
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PumpFilterConfig {
    pub enabled: bool,
    pub pump_window_hours: usize,
    pub pump_threshold_pct: f64,
    pub pause_hours: usize,
}

impl Default for PumpFilterConfig {
    fn default() -> Self {
        PumpFilterConfig {
            enabled: false,
            pump_window_hours: 24,
            pump_threshold_pct: 30.0,
            pause_hours: 24,
        }
    }
}

/// Конфигурация SMA фильтра по OHLC4
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SmaFilterConfig {
    pub enabled: bool,
    pub length: usize,
    /// Вертикальное смещение SMA в процентах (например -1.0 = ниже на 1%)
    pub shift_pct: f64,
}

impl Default for SmaFilterConfig {
    fn default() -> Self {
        SmaFilterConfig {
            enabled: false,
            length: 6,
            shift_pct: 0.0,
        }
    }
}

/// Тип стратегии для выбора в бэктестере
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum StrategyType {
    /// Оригинальный GridBot FSM v3 (без фильтров, максимальная скорость)
    #[serde(rename = "original")]
    GridBotOriginal,
    /// GridBot FSM v3 + фильтры RSI и памп
    #[serde(rename = "with_filters")]
    GridBotWithFilters,
}

impl Default for StrategyType {
    fn default() -> Self {
        StrategyType::GridBotOriginal
    }
}

// ─────────────────────────────────────────────
// ОШИБКИ
// ─────────────────────────────────────────────

#[derive(Debug, thiserror::Error)]
pub enum BacktesterError {
    #[error("данные не найдены для {symbol}")]
    DataNotFound { symbol: String },

    #[error("недостаточно баланса: нужно {needed:.2} USDT, доступно {available:.2} USDT")]
    InsufficientBalance { needed: f64, available: f64 },

    #[error("ошибка загрузки данных: {0}")]
    DataLoadError(String),

    #[error("ошибка Bybit API: {0}")]
    ApiError(String),

    #[error("ошибка ввода-вывода: {0}")]
    IoError(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, BacktesterError>;
