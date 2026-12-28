# contracts/portfolio.contract.md

## Модуль: portfolio/

### Входные типы
- `Fill` (из `types.rs`) — исполненная сделка
- `MarketPrice` (из `types.rs`) — текущая цена для пересчёта PnL

### Выходные типы
- `Account` — обновлённое состояние счёта
- `EquityPoint` — точка на кривой доходности
- `BacktestMetrics` — итоговые метрики (из `pnl.rs`)

### Публичный API

```rust
// manager.rs
impl PortfolioManager {
    pub fn new(initial_balance: f64) -> Self
    pub fn apply_fill(&mut self, fill: &Fill) -> Result<()>
    pub fn on_candle(&mut self, mp: &MarketPrice) -> EquityPoint
    pub fn initial_balance(&self) -> f64
}

// pnl.rs
pub fn calculate_metrics(
    equity_curve: &[EquityPoint],
    fills: &[Fill],
    initial_balance: f64,
    start_time: i64,
    end_time: i64,
) -> BacktestMetrics
```

### Инварианты
1. `account.balance` никогда не уходит в минус — `apply_fill` возвращает `Err(InsufficientBalance)`
2. Комиссия списывается **до** обновления позиции
3. `equity()` = balance + sum(unrealized_pnl всех позиций)
4. `peak_equity` только растёт, никогда не уменьшается

### extract_trades — алгоритм FIFO

```
Входные данные: Vec<Fill> — все сделки в хронологическом порядке

Алгоритм:
1. Для каждого символа отдельная очередь buy-лотов (FIFO)
2. При Buy: добавить {price, qty} в очередь
3. При Sell: списать qty из очереди FIFO, рассчитать PnL каждого лота:
   pnl = (sell_price - buy_price) * qty
4. Если pnl > 0 → в wins, иначе → в losses

Пример:
  Buy  0.1 BTC @ 50000  → очередь: [{50000, 0.1}]
  Buy  0.1 BTC @ 48000  → очередь: [{50000, 0.1}, {48000, 0.1}]
  Sell 0.15 BTC @ 52000 →
    лот1: (52000-50000)*0.1 = +200 → wins
    лот2: (52000-48000)*0.05 = +200 → wins (частичное закрытие)
    очередь: [{48000, 0.05}]
```

### Зависимости
- `crate::types::{Account, Fill, Position, EquityPoint, BacktestMetrics, Side}`
- Никаких внешних зависимостей

---

# contracts/execution.contract.md

## Модуль: execution/

### Входные типы
- `Order` — ордер от стратегии
- `Candle` — текущая свеча

### Выходные типы
- `Vec<Fill>` — исполненные сделки за свечу

### Публичный API

```rust
impl ExecutionSimulator {
    pub fn new() -> Self
    pub fn place_order(&mut self, order: Order)
    pub fn cancel_order(&mut self, order_id: Uuid) -> bool
    pub fn process_candle(&mut self, candle: &Candle) -> Vec<Fill>
    pub fn active_order_count(&self) -> usize
    pub fn active_limits(&self) -> &[Order]
    pub fn cancel_all(&mut self)
}
```

### Инварианты
1. Маркет-ордера исполняются по `candle.open` следующей свечи (не текущей)
2. Лимитный Buy исполняется если `candle.low <= order.price`
3. Лимитный Sell исполняется если `candle.high >= order.price`
4. Порядок исполнения детерминирован: Buy DESC по цене, Sell ASC по цене
5. `Fill.commission` всегда > 0

### Комиссии Bybit
- Maker (лимит): 0.020%
- Taker (маркет): 0.055%
- Комиссия = `fill_price × quantity × rate`

---

# contracts/data.contract.md

## Модуль: data/

### Публичный API

```rust
// ArrowStore
impl ArrowStore {
    pub fn new(symbol: String, candles: Vec<Candle>) -> Self
    pub fn len(&self) -> usize
    pub fn candles(&self) -> &[Candle]          // все свечи
    pub fn range(&self, from_ts: i64, to_ts: i64) -> &[Candle]
    pub fn first_ts(&self) -> Option<i64>
    pub fn last_ts(&self) -> Option<i64>
    pub fn find_gaps(&self, max_gap_ms: i64) -> Vec<(i64, i64)>
}

// DataFeed
impl DataFeed {
    pub fn new(store: ArrowStore, from_ts: i64, to_ts: i64) -> Self
    pub fn next(&mut self) -> Option<MarketPrice>
    pub fn remaining(&self) -> usize
    pub fn progress(&self) -> f64               // [0.0 .. 1.0]
    pub fn store(&self) -> &ArrowStore
}

// ParquetLoader
impl ParquetLoader {
    pub fn new(data_dir: impl Into<PathBuf>) -> Self
    pub fn default_path() -> PathBuf            // ~/.backtester/data
    pub fn load(&self, symbol: &str, from_ts: i64, to_ts: i64) -> Result<ArrowStore>
    pub fn available_symbols(&self) -> Vec<String>
}
```

### Инварианты
1. Свечи в `ArrowStore` всегда отсортированы по `open_time` ASC
2. `DataFeed.next()` возвращает свечи строго в хронологическом порядке
3. `DataFeed` не возвращает свечи вне диапазона [from_ts, to_ts]

---

# contracts/strategy_gridbot.contract.md

## Модуль: strategy/gridbot.rs

### Параметры (GridBotConfig)
```rust
pub struct GridBotConfig {
    pub direction: GridDirection,   // Long или Short
    pub base_order_pct: f64,        // % от equity на Base Order (например 2.0)
    pub take_profit_pct: f64,       // TP в % от avg_price (например 1.0)
    pub max_so: usize,              // макс Safety Orders (0 = только BO)
    pub so_step_pct: f64,           // шаг первого SO в % (например 1.0)
    pub so_volume_scale: f64,       // масштаб объёма SO (например 1.3)
    pub so_step_scale: f64,         // масштаб шага SO (например 1.1)
}
```

### FSM состояния
```
Idle → WaitPosition → BuildGrid → PlaceSo → Active → WaitClose → CancelSo → Idle
```

### Логика on_candle
```
IDLE:
  qty = (base_order_pct/100) * equity / close
  PlaceOrder(Market side qty, label="BO")
  state = WaitPosition

WAIT_POSITION:
  Если in_position (on_fill обновил avg_entry_price):
    base_price = avg_entry_price
    build_grid(base_price, equity)
    state = BuildGrid → PlaceSo (сразу)

PLACE_SO:
  Для каждого уровня grid:
    PlaceOrder(Limit side price qty, label="SO{i}")
  state = Active

ACTIVE (каждую свечу):
  tp_price = avg_entry_price * (1 ± take_profit_pct/100)
  Отменить предыдущий TP ордер
  PlaceOrder(Limit close_side tp_price position_size, label="TP +X%")

ACTIVE (позиция закрылась):
  state = WaitClose → CancelSo

CANCEL_SO:
  CancelOrder для всех неисполненных SO
  reset_cycle() → state = Idle, allow_cycle = true
```

### Расчёт уровней сетки
```
prev_price = base_price
for i in 1..=max_so:
  dev = (so_step_pct/100) * so_step_scale^(i-1)
  level = prev_price * (1 - dev)   # Long
  cash  = (base_order_pct/100) * equity * so_volume_scale^(i-1)
  qty   = cash / level
  prev_price = level
```

### Расчёт средней цены (on_fill)
```
При Fill с label "BO" или "SO{n}":
  avg = (avg * size + fill_price * fill_qty) / (size + fill_qty)
  size += fill_qty
```

### Метки для графика
- Base Order: `"BO"`
- Safety Orders: `"SO1"`, `"SO2"`, ..., `"SO{N}"`
- Take Profit: `"TP +1.0%"` (с реальным значением %)

---

# contracts/backtest_engine.contract.md

## Модуль: backtest/

### Порядок событий на каждой свече

```
1. feed.next()                          → MarketPrice (или None = конец)
2. execution.process_candle(candle)     → Vec<Fill>
3. Для каждого Fill:
   a. portfolio.apply_fill(fill)
   b. strategy.on_fill(fill, account)  → Vec<StrategyAction>
   c. dispatch StrategyAction
4. strategy.on_candle(mp, account)      → Vec<StrategyAction>
5. dispatch StrategyAction
6. portfolio.on_candle(mp)              → EquityPoint
7. Добавить EquityPoint в equity_curve
```

### Инварианты
1. Маркет-ордера из свечи N исполняются на свече N+1 (по open)
2. Лимитные ордера проверяются на той же свече где они размещены
   (если цена уже подходит — исполняются немедленно)
3. Порядок детерминирован: одни данные → одинаковый результат

### BacktestRunner

```rust
impl BacktestRunner {
    pub fn new(store: ArrowStore) -> Self
    pub fn run(&self, config: &BacktestConfig) -> Result<BacktestResult>
}
```

---

# contracts/api.contract.md

## Модуль: api/ (Tauri IPC)

### Команды (invoke из Svelte)

```typescript
// Список доступных символов
await invoke<string[]>('get_symbols')

// Свечи для графика
await invoke<CandleResponse>('get_candles', {
  request: { symbol: 'BTCUSDT', from_ts: 1700000000000, to_ts: 1710000000000 }
})

// Запуск бэктеста
await invoke<BacktestResult>('run_backtest', {
  config: {
    symbol: 'BTCUSDT',
    initial_balance: 10000.0,
    start_time: 1700000000000,
    end_time: 1710000000000,
    strategy: {
      type: 'Dca',
      interval_candles: 60,
      order_size_usdt: 100.0,
      max_orders: null,
      take_profit_pct: 20.0
    }
  }
})
```

### BacktestResult (структура ответа)

```typescript
interface BacktestResult {
  metrics: {
    total_return_pct: number
    total_realized_pnl: number
    total_commission: number
    max_drawdown_pct: number
    sharpe_ratio: number
    sortino_ratio: number
    total_trades: number
    winning_trades: number
    losing_trades: number
    win_rate_pct: number
    profit_factor: number
    avg_win_usdt: number
    avg_loss_usdt: number
    start_time: number
    end_time: number
    initial_balance: number
    final_equity: number
  }
  equity_curve: Array<{ timestamp: number; equity: number; drawdown_pct: number }>
  trade_markers: Array<{
    timestamp: number
    price: number
    side: 'Buy' | 'Sell'
    quantity: number
    label: string | null
  }>
  fills: Fill[]
}
```
