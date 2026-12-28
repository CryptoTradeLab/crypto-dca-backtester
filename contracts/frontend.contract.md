# contracts/frontend.contract.md

## Стек

- **Tauri 2** — десктоп-оболочка, нативный IPC
- **Svelte 5** — UI-фреймворк (без Virtual DOM)
- **Lightweight Charts 4 (TradingView)** — свечной график и equity
- **TypeScript** — типизация всего фронтенда

---

## Структура файлов

```
frontend/
├── src-tauri/
│   ├── tauri.conf.json
│   └── src/main.rs          ← регистрирует Tauri commands
└── src/
    ├── app.svelte            ← корневой layout: sidebar + main
    ├── chart/
    │   ├── ChartContainer.svelte   ← главный свечной график
    │   ├── TradeMarkers.ts         ← маркеры сделок + пунктирные линии
    │   └── data_provider.ts        ← запрос свечей у Rust по диапазону
    ├── equity/
    │   ├── EquityChart.svelte      ← кривая equity (Lightweight Charts)
    │   └── DrawdownChart.svelte    ← кривая drawdown красной заливкой
    ├── forms/
    │   └── GridBotParams.svelte    ← панель параметров GridBot FSM
    ├── metrics/
    │   └── MetricsBar.svelte       ← строка с 6 метриками внизу
    └── services/
        └── core_client.ts          ← Tauri invoke/listen обёртка
```

---

## IPC — Tauri команды

```typescript
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

// Список доступных символов (папки в ~/.backtester/data/)
const symbols = await invoke<string[]>('get_symbols')

// Свечи для отображения на графике
const { candles } = await invoke<CandleResponse>('get_candles', {
  request: { symbol: 'BTCUSDT', from_ts: number, to_ts: number }
})

// Запуск бэктеста → возвращает полный результат
const result = await invoke<BacktestResult>('run_backtest', { config })
```

---

## Типы данных (TypeScript)

```typescript
interface Candle {
  symbol: string
  open_time: number   // timestamp ms
  open: number
  high: number
  low: number
  close: number
  volume: number
}

interface TradeMarker {
  timestamp: number
  price: number
  side: 'Buy' | 'Sell'
  quantity: number
  label: string | null  // "BO", "SO1", "TP +1.0%"
}

interface EquityPoint {
  timestamp: number
  equity: number
  drawdown_pct: number
}

interface BacktestMetrics {
  total_return_pct: number
  max_drawdown_pct: number
  sharpe_ratio: number
  sortino_ratio: number
  total_trades: number
  win_rate_pct: number
  profit_factor: number
  total_commission: number
  final_equity: number
  initial_balance: number
}

interface BacktestResult {
  metrics: BacktestMetrics
  equity_curve: EquityPoint[]
  trade_markers: TradeMarker[]
}

interface GridBotConfig {
  symbol: string
  initial_balance: number
  commission_pct: number       // НОВОЕ ПОЛЕ — комиссия %
  start_time: number
  end_time: number
  strategy: {
    type: 'GridBot'
    direction: 'Long' | 'Short'
    base_order_pct: number
    take_profit_pct: number
    max_so: number
    so_step_pct: number
    so_volume_scale: number
    so_step_scale: number
  }
}
```

---

## ChartContainer.svelte

### Инициализация Lightweight Charts

```typescript
import { createChart, CrosshairMode, LineStyle } from 'lightweight-charts'

const chart = createChart(container, {
  layout: { background: { color: 'transparent' }, textColor: '#888' },
  grid: { vertLines: { color: 'rgba(0,0,0,0.06)' }, horzLines: { color: 'rgba(0,0,0,0.06)' } },
  crosshair: { mode: CrosshairMode.Normal },
  timeScale: { timeVisible: true, secondsVisible: false },
})

const candleSeries = chart.addCandlestickSeries({
  upColor: '#1D9E75', downColor: '#D85A30',
  borderUpColor: '#085041', borderDownColor: '#993C1D',
  wickUpColor: '#085041', wickDownColor: '#993C1D',
})
```

### Загрузка свечей (только видимый диапазон)

При скролле и зуме запрашивать только видимые свечи:

```typescript
chart.timeScale().subscribeVisibleLogicalRangeChange(async (range) => {
  if (!range) return
  const { from, to } = chart.timeScale().getVisibleRange()
  const { candles } = await invoke('get_candles', {
    request: { symbol, from_ts: from * 1000, to_ts: to * 1000 }
  })
  candleSeries.setData(candles.map(c => ({
    time: c.open_time / 1000,
    open: c.open, high: c.high, low: c.low, close: c.close
  })))
})
```

---

## TradeMarkers.ts

### Маркеры входа и выхода

```typescript
import { SeriesMarkerPosition, SeriesMarkerShape } from 'lightweight-charts'

function buildMarkers(trades: TradeMarker[]) {
  return trades.map(t => {
    const isEntry = t.label === 'BO' || t.label?.startsWith('SO')
    return {
      time: t.timestamp / 1000,
      position: isEntry ? 'belowBar' : 'aboveBar',
      color: isEntry ? '#378ADD' : '#7F77DD',
      shape: isEntry ? 'arrowUp' : 'arrowDown',
      text: t.label ?? '',
      size: t.label === 'BO' ? 1.5 : 1,   // BO крупнее SO
    }
  })
}

candleSeries.setMarkers(buildMarkers(result.trade_markers))
```

Lightweight Charts нативно поддерживает `arrowUp` / `arrowDown` — это треугольники
с острием указывающим на цену. Позиция `belowBar`/`aboveBar` размещает маркер
под/над свечой, острие касается цены входа/выхода.

### Пунктирные линии вход → выход

Для каждого цикла (BO + TP) рисуем отдельный LineSeries:

```typescript
function drawTradeLine(entryTs: number, exitTs: number, entryPrice: number) {
  const line = chart.addLineSeries({
    color: '#378ADD',
    lineWidth: 1,
    lineStyle: LineStyle.Dashed,
    priceLineVisible: false,
    lastValueVisible: false,
    crosshairMarkerVisible: false,
  })
  line.setData([
    { time: entryTs / 1000, value: entryPrice },
    { time: exitTs / 1000, value: entryPrice },
  ])
  return line
}
```

Линия горизонтальная (от цены входа BO до момента TP) — показывает удержание позиции.

---

## EquityChart.svelte + DrawdownChart.svelte

### Equity — зелёная кривая

```typescript
const equityChart = createChart(equityContainer, {
  height: 70,
  layout: { background: { color: 'transparent' } },
  rightPriceScale: { visible: false },
  leftPriceScale: { visible: false },
  timeScale: { visible: false },
  crosshair: { mode: CrosshairMode.Normal },
  handleScroll: false,
  handleScale: false,
})

const equitySeries = equityChart.addAreaSeries({
  lineColor: '#1D9E75',
  topColor: 'rgba(29,158,117,0.15)',
  bottomColor: 'rgba(29,158,117,0)',
  lineWidth: 1.5,
  priceLineVisible: false,
})

equitySeries.setData(result.equity_curve.map(p => ({
  time: p.timestamp / 1000,
  value: p.equity,
})))
```

### Drawdown — красная заливка

```typescript
const ddSeries = drawdownChart.addAreaSeries({
  lineColor: '#E24B4A',
  topColor: 'rgba(226,75,74,0.3)',
  bottomColor: 'rgba(226,75,74,0.02)',
  lineWidth: 1,
  priceLineVisible: false,
  invertFilledArea: false,
})

ddSeries.setData(result.equity_curve.map(p => ({
  time: p.timestamp / 1000,
  value: p.drawdown_pct,  // уже положительное число (% просадки)
})))
```

### Синхронизация crosshair между тремя графиками

```typescript
// Вертикальная линия бежит одновременно на свечном, equity и drawdown
function syncCrosshair(sourceChart, targetCharts) {
  sourceChart.subscribeCrosshairMove(param => {
    if (!param.time) return
    targetCharts.forEach(tc => {
      tc.setCrosshairPosition(param.point?.x ?? 0, param.time)
    })
  })
}

syncCrosshair(chart, [equityChart, drawdownChart])
syncCrosshair(equityChart, [chart, drawdownChart])
syncCrosshair(drawdownChart, [chart, equityChart])
```

### Клик по equity → перемотка свечного графика

```typescript
equityChart.subscribeClick(param => {
  if (!param.time) return
  // Перематываем свечной график к этому timestamp
  chart.timeScale().scrollToPosition(
    chart.timeScale().timeToCoordinate(param.time) ?? 0,
    false
  )
  // Или задаём видимый диапазон ±3 дня от точки клика
  const t = param.time as number
  chart.timeScale().setVisibleRange({
    from: t - 3 * 24 * 3600,
    to:   t + 3 * 24 * 3600,
  })
})
```

---

## GridBotParams.svelte

### Все поля панели

| Поле | Тип | Дефолт | Описание |
|---|---|---|---|
| Direction | toggle Long/Short | Long | Цвет: зелёный/красный |
| Base Order % | number 0.1 step | 2.0 | % от equity на BO |
| Take Profit % | number 0.1 step | 1.0 | TP от avg price |
| Max Safety Orders | integer | 20 | 0 = без SO |
| SO Step % | number 0.1 step | 1.0 | Шаг первого SO |
| Step Scale | number 0.1 step | 1.1 | Масштаб шага SO |
| Volume Scale | number 0.1 step | 1.3 | Масштаб объёма SO |
| С даты | date picker | 2024-01-01 | start_time → timestamp |
| По дату | date picker | 2024-12-31 | end_time → timestamp |
| Баланс (USDT) | number 100 step | 1000 | initial_balance |
| Комиссия % | number 0.01 step | 0.1 | commission_pct — в одну строку с балансом |

Баланс и Комиссия — `display: grid; grid-template-columns: 1fr 1fr; gap: 6px`

### Symbol picker

Тикер в topbar — кликабельный. При клике показывает выпадающий список
из `invoke('get_symbols')`. Выбор символа → перезагрузка свечей.

```svelte
<script>
  let symbols: string[] = []
  let showPicker = false

  async function openPicker() {
    symbols = await invoke('get_symbols')
    showPicker = true
  }

  function selectSymbol(s: string) {
    currentSymbol = s
    showPicker = false
    loadCandles()
  }
</script>

<button on:click={openPicker}>
  {currentSymbol} <i class="ti ti-chevron-down"></i>
</button>

{#if showPicker}
  <div class="symbol-dropdown">
    {#each symbols as s}
      <div class="symbol-item" on:click={() => selectSymbol(s)}>{s}</div>
    {/each}
  </div>
{/if}
```

---

## MetricsBar.svelte

6 метрик в одну строку внизу экрана:

| Метрика | Источник | Цвет |
|---|---|---|
| Доходность | `total_return_pct` | зелёный если > 0, красный если < 0 |
| Max Drawdown | `max_drawdown_pct` | всегда красный |
| Sharpe | `sharpe_ratio` | нейтральный |
| Сделок | `total_trades` | нейтральный |
| Win Rate | `win_rate_pct` | зелёный если > 50% |
| Profit Factor | `profit_factor` | зелёный если > 1 |

---

## Инварианты UI

1. Кнопка «Запустить» блокируется на время выполнения (`disabled`, текст «Считаю...»)
2. При смене символа свечи перезагружаются немедленно, результат бэктеста сбрасывается
3. Маркеры сделок на графике показываются только если тогл «Сделки» включён
4. Пунктирные линии рисуются только между BO и соответствующим TP того же цикла
5. Клик по equity или drawdown → свечной график перематывается к этой дате
6. Вертикальная crosshair-линия синхронна на всех трёх графиках одновременно
7. Timeframe switcher (1m/5m/15m/1h/4h/1D) — агрегация свечей на стороне Rust


---

## Оптимизатор — Вариант 3В (Этап 2)

### Концепция

Два режима приложения переключаются вкладками в topbar:
- **Бэктест** — текущий режим, фиксированные параметры → один прогон
- **Оптимизатор** — диапазоны параметров → тысячи прогонов → Scatter plot

При переключении вкладки:
- Сайдбар меняется: `GridBotParams.svelte` ↔ `OptimizerParams.svelte`
- Основная область меняется: свечной график ↔ Scatter plot результатов
- Topbar: символ и таймфреймы остаются, вкладки слева от символа

---

### Структура файлов (добавить к существующим)

```
frontend/src/
├── optimizer/
│   ├── OptimizerParams.svelte   ← сайдбар с диапазонами параметров
│   ├── ScatterPlot.svelte        ← scatter plot результатов (SVG/Canvas)
│   ├── ResultDetail.svelte       ← карточка выбранной точки
│   └── optimizer_client.ts      ← типы и invoke для оптимизатора
```

---

### Переключатель вкладок (добавить в app.svelte)

```svelte
<!-- В topbar, ЛЕВЕЕ символа -->
<div class="mode-tabs">
  <button
    class="mode-tab"
    class:active={mode === 'backtest'}
    onclick={() => mode = 'backtest'}
  >Бэктест</button>
  <button
    class="mode-tab"
    class:active={mode === 'optimizer'}
    onclick={() => mode = 'optimizer'}
  >Оптимизатор</button>
</div>
```

CSS:
```css
.mode-tabs {
  display: flex;
  border: 0.5px solid var(--color-border-secondary);
  border-radius: 20px;
  overflow: hidden;
}
.mode-tab {
  padding: 3px 14px;
  font-size: 11px;
  font-weight: 500;
  border: none;
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
}
.mode-tab.active {
  background: var(--color-text-primary);
  color: var(--color-background-primary);
}
```

Переменная состояния в `app.svelte`:
```svelte
let mode: 'backtest' | 'optimizer' | 'universe' | 'settings' = $state('backtest')
```

Topbar:
```
[ Бэктест ] [ Оптимизатор ] [ Вселенная ] [ ⚙ ]
```

---

### OptimizerParams.svelte

Сайдбар в режиме оптимизатора. Вместо фиксированных значений — диапазоны.

Каждый параметр: два поля `от` и `до` + поле `шаг`.

```svelte
<!-- Пример одного параметра -->
<div class="param-group">
  <div class="param-label">Take Profit %</div>
  <div class="param-range">
    <input type="number" bind:value={tp_from} placeholder="от" step="0.1" />
    <span>—</span>
    <input type="number" bind:value={tp_to}   placeholder="до" step="0.1" />
    <input type="number" bind:value={tp_step}  placeholder="шаг" step="0.1" style="width:52px" />
  </div>
</div>
```

Внизу сайдбара:
- Счётчик комбинаций: `Комбинаций: N` (пересчитывается реактивно)
- Критерий: выпадающий список `Sharpe | Return | Drawdown | Balanced`
- Кнопка `▶ Запустить оптимизацию` (блокируется во время выполнения)

Счётчик комбинаций:
```typescript
function countCombinations(from: number, to: number, step: number): number {
  if (step <= 0) return 0
  return Math.floor((to - from) / step) + 1
}

const totalCombinations = $derived(
  countCombinations(tp_from, tp_to, tp_step) *
  countCombinations(step_from, step_to, step_step) *
  // ... остальные параметры
)
```

---

### ScatterPlot.svelte

Основная область в режиме оптимизатора. Каждый прогон = точка.

**Оси (выбираются выпадающими списками над графиком):**
- X: Max Drawdown % (→ плохо), Sharpe, Win Rate
- Y: Total Return % (↑ лучше), Profit Factor, Sharpe
- Цвет точек: Sharpe (зелёный = высокий, красный = низкий)
- Размер точек: Profit Factor (больше PF = крупнее точка)

**Лучшая точка** — всегда обведена оранжевым кольцом.

**Взаимодействие:**
- Hover на точку → тултип: TP=1.0, Step=1.0, Sharpe=3.24, Return=+41%
- Клик на точку → выделяется, `ResultDetail.svelte` показывает полные метрики
- Двойной клик → запускает полный бэктест с этими параметрами и переключает в режим Бэктест

**Реализация:** SVG с `<circle>` на каждую точку. При тысячах точек — Canvas 2D.

```svelte
<!-- Переключатель осей над графиком -->
<div class="axis-controls">
  <label>
    Ось X
    <select bind:value={axisX}>
      <option value="drawdown">Max Drawdown %</option>
      <option value="sharpe">Sharpe Ratio</option>
      <option value="winrate">Win Rate %</option>
    </select>
  </label>
  <label>
    Ось Y
    <select bind:value={axisY}>
      <option value="return">Total Return %</option>
      <option value="pf">Profit Factor</option>
      <option value="sharpe">Sharpe Ratio</option>
    </select>
  </label>
</div>
```

---

### ResultDetail.svelte

Карточка выбранной точки — показывается под scatter plot.

```
[ TP: 1.0% ] [ Step: 1.0% ] [ VolScale: 1.3 ] [ MaxSO: 15 ]
[ Sharpe: 3.24 ] [ Return: +41.2% ] [ MaxDD: -6.1% ] [ PF: 2.87 ]
                                          [ ▶ Открыть бэктест ]
```

Кнопка «Открыть бэктест» → копирует параметры в `GridBotParams`,
переключает `mode = 'backtest'`, запускает прогон.

---

### optimizer_client.ts — типы и IPC

```typescript
export interface OptimizerConfig {
  symbol: string
  initial_balance: number
  commission_pct: number
  start_time: number
  end_time: number
  target: 'MaxSharpe' | 'MaxReturn' | 'MinDrawdown' | 'Balanced'
  param_grid: {
    take_profit_pct:  [number, number, number]  // [from, to, step]
    so_step_pct:      [number, number, number]
    so_volume_scale:  [number, number, number]
    so_step_scale:    [number, number, number]
    max_so:           [number, number, number]
    base_order_pct:   [number, number, number]
  }
}

export interface OptimizationPoint {
  config: {
    take_profit_pct: number
    so_step_pct: number
    so_volume_scale: number
    so_step_scale: number
    max_so: number
    base_order_pct: number
  }
  metrics: BacktestMetrics
  score: number
  rank: number
}

export interface OptimizationResult {
  points: OptimizationPoint[]
  best: OptimizationPoint
  total_runs: number
  elapsed_ms: number
}

export async function runOptimizer(config: OptimizerConfig): Promise<OptimizationResult> {
  return invoke<OptimizationResult>('run_optimizer', { config })
}
```

---

### Изменения в app.svelte (добавить к существующему)

```svelte
<!-- Условный рендер основной области -->
{#if mode === 'backtest'}
  <!-- существующий ChartContainer + EquityChart + DrawdownChart -->
{:else}
  <ScatterPlot results={optimizerResult} bind:selected={selectedPoint} />
  <ResultDetail
    point={selectedPoint}
    on:open-backtest={(e) => {
      applyParamsFromOptimizer(e.detail)
      mode = 'backtest'
      handleRun(currentConfig)
    }}
  />
{/if}

<!-- Условный рендер сайдбара -->
{#if mode === 'backtest'}
  <GridBotParams {symbol} {running} onrun={handleRun} />
{:else}
  <OptimizerParams {symbol} {running} onrun={handleOptimize} />
{/if}
```

---

### Инварианты UI оптимизатора

1. Счётчик комбинаций пересчитывается реактивно при каждом изменении диапазона
2. Кнопка «Запустить» блокируется если комбинаций = 0 или > 50 000 (предупреждение)
3. Лучшая точка на scatter всегда обведена — даже если пользователь выбрал другую
4. Двойной клик на точку → переключает в режим Бэктест и сразу запускает прогон
5. При переключении вкладок результаты сохраняются (не сбрасываются)
6. Прогресс оптимизации показывается в кнопке: «Считаю... 450/2304»

---

## Вселенная — групповой оптимизатор (Этап 3)

Отдельная вкладка, **не** внутри `OptimizerParams.svelte`. Редкий режим: фильтр рынка → превью тикеров → последовательный прогон по каждому.

Контракт бэкенда: `contracts/optimizer_universe.contract.md`.

### AppMode

```typescript
type AppMode = 'backtest' | 'optimizer' | 'universe' | 'settings'
```

### Структура файлов

```
frontend/src/universe/
├── UniverseParams.svelte   ← сайдбар: фильтр, превью, параметры сетки, запуск
└── universe_client.ts      ← IPC-типы и invoke/listen
```

### universe_client.ts — команды и события

```typescript
// Команды
getUniverse(filter: UniverseFilter): Promise<UniverseResult>
runOptimizerUniverse(config: MultiOptimizerConfig, callbacks): Promise<void>
stopOptimizer(): Promise<void>   // общий с одиночным оптимизатором

// События
'optimizer-universe-progress'  // phase: checking_data | downloading | optimizing
'optimizer-universe-symbol'    // тикер готов, запись в SQLite на бэкенде
'optimizer-universe-error'     // toast, прогон продолжается
'optimizer-universe-done'      // сводка прогона
```

### UniverseFilter / UniverseResult

```typescript
interface UniverseFilter {
  min_volume: number   // default 1e6
  max_volume: number   // default 1e9
  top_n: number        // 3..200
  mode: 'standard' | 'copy' | 'both'
}

interface UniverseResult {
  symbols: string[]              // отсортированы по market cap desc
  rejected: { symbol: string | null; reason: string }[]
}
```

### MultiOptimizerConfig

```typescript
interface MultiOptimizerConfig {
  symbols: string[]           // зафиксирован после превью
  universe_run_id: string     // UUID, генерирует фронт при старте
  base: OptimizerConfig       // поле symbol игнорируется бэкендом
}
```

Поле `universe_run_id` сохраняется в `config_json` истории — для блока «Лучший по всем» в UI.

### UniverseParams.svelte

- Фильтр: min/max volume, top-N, mode (standard/copy/both)
- «Обновить список» → `getUniverse` + loading spinner
- Превью N символов, collapsible `rejected`
- Параметры сетки оптимизации (как в OptimizerParams)
- «Запустить вселенную» → soft confirm при N > 50
- Оценка: `N тикеров × M комбинаций`

### app.svelte — layout вселенной

- Сайдбар: `UniverseParams` (не scatter plot одиночного оптимизатора)
- Основная область: прогресс 3 строки, toast на `-error`, сводка, «Лучший по всем»
- `universeRunning` блокирует одиночный оптимизатор (`OptimizerParams.disabled`)
- `optimizerRunning` блокирует запуск вселенной

Прогресс (3 строки):

```
BTCUSDT  3/40
Докачка… 67%
Комбинации 450/2304
```

### Инварианты UI вселенной

1. Вкладка «Вселенная» отдельна от «Оптимизатор» — разный layout
2. Список тикеров фиксируется на момент превью (до запуска)
3. История обновляется после каждого `optimizer-universe-symbol` (бэкенд save + `loadOptimizationHistory`)
4. Ошибка тикера → toast 8с, прогон продолжается
5. `stop_optimizer` прерывает очередь; сохранённые тикеры остаются в истории
6. «Лучший по всем» — только записи с тем же `universe_run_id`
7. История оптимизаций без лимита 100 записей (задача 37)

---

## Настройки — раздел Settings (Этап 2)

### Как открывается

Кнопка-иконка шестерёнки в правом углу topbar. При клике `mode` переключается в `'settings'`. Весь основной экран заменяется на `SettingsPage.svelte`. Кнопка подсвечивается (тёмный фон) когда настройки открыты.

```svelte
<!-- В topbar, крайний правый элемент -->
<button
  class="settings-btn"
  class:active={mode === 'settings'}
  onclick={() => mode = mode === 'settings' ? 'backtest' : 'settings'}
  title="Настройки"
>
  <i class="ti ti-settings"></i>
</button>
```

```css
.settings-btn {
  width: 28px;
  height: 28px;
  border-radius: var(--border-radius-md);
  border: 0.5px solid var(--color-border-secondary);
  background: transparent;
  display: flex;
  align-items: center;
  justify-content: center;
  cursor: pointer;
  color: var(--color-text-secondary);
  margin-left: auto;
}
.settings-btn.active {
  background: var(--color-text-primary);
  color: var(--color-background-primary);
  border-color: var(--color-text-primary);
}
```

Условный рендер в `app.svelte`:
```svelte
{#if mode === 'settings'}
  <SettingsPage bind:mode />
{:else}
  <!-- обычный layout: сайдбар + график -->
{/if}
```

---

### SettingsPage.svelte — layout

```
┌─────────────────────────────────────────────────┐
│ topbar (общий, mode-tabs скрыты в режиме settings│
├──────────────┬──────────────────────────────────┤
│ NavPanel     │ content area                     │
│ 200px        │ flex:1                           │
│              │                                  │
│ Данные       │  (выбранный раздел)              │
│ Стратегии ←  │                                  │
│ API ключи    │                                  │
│              │                                  │
│ ── Общие ──  │                                  │
│ Внешний вид  │                                  │
│ Папки        │                                  │
└──────────────┴──────────────────────────────────┘
```

```svelte
<script lang="ts">
  type SettingsSection = 'data' | 'strategies' | 'api_keys' | 'appearance' | 'folders'
  let section: SettingsSection = $state('strategies')
</script>

<div class="settings-page">
  <NavPanel bind:section />
  <div class="settings-content">
    {#if section === 'data'}
      <DataSettings />
    {:else if section === 'strategies'}
      <StrategyLibrary />
    {:else if section === 'api_keys'}
      <ApiKeysSettings />
    {/if}
  </div>
</div>
```

```css
.settings-page {
  display: grid;
  grid-template-columns: 200px 1fr;
  height: 100%;
  overflow: hidden;
}
.settings-content {
  display: flex;
  flex-direction: column;
  overflow: hidden;
}
```

---

### NavPanel.svelte

```svelte
<nav class="nav-panel">
  <div class="nav-section">настройки</div>
  <NavItem icon="ti-database"  label="Данные"      key="data"       bind:section />
  <NavItem icon="ti-code"      label="Стратегии"   key="strategies" bind:section />
  <NavItem icon="ti-key"       label="API ключи"   key="api_keys"   bind:section />
  <div class="nav-section">общие</div>
  <NavItem icon="ti-palette"   label="Внешний вид" key="appearance" bind:section />
  <NavItem icon="ti-folder"    label="Папки"       key="folders"    bind:section />
</nav>
```

```css
.nav-panel {
  border-right: 0.5px solid var(--color-border-tertiary);
  padding: 12px 8px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  background: var(--color-background-secondary);
}
.nav-section {
  font-size: 10px;
  color: var(--color-text-tertiary);
  letter-spacing: .06em;
  padding: 10px 10px 4px;
  font-weight: 500;
}
.nav-item {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 10px;
  border-radius: var(--border-radius-md);
  cursor: pointer;
  color: var(--color-text-secondary);
  font-size: 12px;
  border: 0.5px solid transparent;
}
.nav-item.active {
  background: var(--color-background-primary);
  color: var(--color-text-primary);
  font-weight: 500;
  border-color: var(--color-border-tertiary);
}
```

---

### DataSettings.svelte

#### TypeScript типы

```typescript
interface TickerStatus {
  symbol:      string
  last_candle: string    // ISO date "2026-06-21"
  size_mb:     number
  candle_count: number
  status:      'ok' | 'stale' | 'missing'
  // ok = последняя свеча вчера/сегодня
  // stale = последняя свеча > 2 дней назад
  // missing = нет файлов
}

interface DataStats {
  total_tickers:  number
  total_size_gb:  number
  total_candles:  number
  last_updated:   string   // ISO date
}

// Tauri команды
const stats   = await invoke<DataStats>('get_data_stats')
const tickers = await invoke<TickerStatus[]>('get_ticker_statuses')
await invoke('download_symbol', { symbol: 'BNBUSDT', days: 365 })
await invoke('update_all_tickers', { days: 7 })
```

#### Цвета статусов

```css
.status-dot { width: 7px; height: 7px; border-radius: 50%; display: inline-block; margin-right: 4px; }
.status-dot.ok      { background: #1D9E75; }
.status-dot.stale   { background: #EF9F27; }
.status-dot.missing { background: #E24B4A; }
```

#### Карточки сводки

```css
.stats-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 8px;
  padding: 12px 16px;
}
.stat-card {
  background: var(--color-background-secondary);
  border-radius: var(--border-radius-md);
  padding: 10px 12px;
}
.stat-label { font-size: 10px; color: var(--color-text-tertiary); }
.stat-value { font-size: 18px; font-weight: 500; margin-top: 2px; }
```

#### Таблица тикеров

```css
.ticker-table { width: 100%; border-collapse: collapse; font-size: 12px; }
.ticker-table th {
  padding: 5px 10px;
  text-align: left;
  font-size: 9px;
  font-weight: 500;
  color: var(--color-text-tertiary);
  letter-spacing: .05em;
  border-bottom: 0.5px solid var(--color-border-tertiary);
  background: var(--color-background-secondary);
  position: sticky;
  top: 0;
}
.ticker-table td { padding: 6px 10px; border-bottom: 0.5px solid var(--color-border-tertiary); }
.ticker-table tr:hover td { background: var(--color-background-secondary); }
```

#### Стриминг прогресса обновления

```svelte
<script lang="ts">
  import { listen } from '@tauri-apps/api/event'
  let progress = $state('')
  let downloading = $state(false)

  async function updateAll() {
    downloading = true
    // Слушаем события прогресса от Rust
    const unlisten = await listen<string>('download_progress', e => {
      progress = e.payload
    })
    await invoke('update_all_tickers', { days: 7 })
    unlisten()
    downloading = false
  }
</script>

<!-- Кнопка с прогрессом -->
<button class="update-all-btn" onclick={updateAll} disabled={downloading}>
  {#if downloading}
    ⏳ {progress || 'Обновляю...'}
  {:else}
    ↻ Обновить все тикеры
  {/if}
</button>
```

---

### StrategyLibrary.svelte

#### TypeScript типы

```typescript
interface Strategy {
  id:          number
  name:        string
  description: string
  source_type: 'builtin' | 'pine_script' | 'text_description'
  created_at:  string
  versions:    StrategyVersion[]
}

interface StrategyVersion {
  id:          number
  strategy_id: number
  version:     string        // 'v1', 'v2', ...
  description: string        // что изменилось
  source_pine: string | null // исходный Pine Script
  source_text: string | null // текстовое описание
  lua_code:    string        // сгенерированный Lua
  is_active:   boolean
  created_at:  string
  ai_provider: string | null // 'gemini' | 'groq' | 'claude'
}

// Tauri команды
const strategies = await invoke<Strategy[]>('get_strategies')
await invoke('set_active_version', { version_id: number })
await invoke('delete_strategy_version', { version_id: number })
await invoke('save_strategy_version', {
  strategy_id, version, description, source_pine, lua_code, provider
})
```

#### StrategyCard.svelte — структура

```svelte
<div class="strategy-card">
  <div class="sc-header">
    <div class="sc-icon"><!-- иконка по source_type --></div>
    <div class="sc-meta">
      <div class="sc-name">{strategy.name}</div>
      <div class="sc-tags">
        <span class="tag">{sourceLabel(strategy.source_type)}</span>
        <span class="tag">{strategy.versions.length} версий</span>
      </div>
    </div>
    <div class="sc-actions">
      <button class="icon-btn" title="Редактировать"><i class="ti ti-edit"></i></button>
      <button class="icon-btn primary" title="Новая версия через ИИ">
        <i class="ti ti-git-branch"></i>
      </button>
    </div>
  </div>

  <div class="versions-list">
    {#each strategy.versions as ver}
      <VersionRow {ver} on:run on:copy on:delete />
    {/each}
  </div>

  <button class="add-version-btn" onclick={() => openModal(strategy, 'new_version')}>
    <i class="ti ti-sparkles"></i>
    создать новую версию через ИИ
  </button>
</div>
```

```css
.strategy-card {
  border: 0.5px solid var(--color-border-tertiary);
  border-radius: var(--border-radius-lg);
  overflow: hidden;
  margin-bottom: 12px;
}
.sc-header {
  padding: 10px 14px;
  display: flex;
  align-items: center;
  gap: 10px;
  border-bottom: 0.5px solid var(--color-border-tertiary);
}
.sc-icon {
  width: 32px; height: 32px;
  border-radius: var(--border-radius-md);
  background: var(--color-background-secondary);
  display: flex; align-items: center; justify-content: center;
  flex-shrink: 0;
}
.sc-name { font-size: 13px; font-weight: 500; }
.sc-tags { display: flex; gap: 4px; margin-top: 3px; }
```

#### VersionRow.svelte

```css
.version-row {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 6px 14px;
  cursor: pointer;
  border: 0.5px solid transparent;
  border-radius: var(--border-radius-md);
  margin: 2px 6px;
}
.version-row:hover { background: var(--color-background-secondary); }
.version-row:hover .ver-actions { opacity: 1; }

.ver-badge {
  font-size: 10px; font-weight: 500;
  padding: 2px 7px;
  border-radius: 20px;
  border: 0.5px solid var(--color-border-secondary);
  min-width: 32px; text-align: center;
}
.ver-badge.active {
  background: var(--color-text-primary);
  color: var(--color-background-primary);
  border-color: var(--color-text-primary);
}
.ver-desc  { font-size: 12px; color: var(--color-text-secondary); flex: 1; }
.ver-date  { font-size: 10px; color: var(--color-text-tertiary); white-space: nowrap; }
.ver-actions { display: flex; gap: 4px; opacity: 0; transition: opacity .15s; }

.ver-btn {
  font-size: 10px; padding: 2px 8px;
  border-radius: 20px;
  border: 0.5px solid var(--color-border-secondary);
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer; white-space: nowrap;
}
.ver-btn.run {
  background: var(--color-background-success);
  color: var(--color-text-success);
  border-color: var(--color-border-success);
}

.add-version-btn {
  display: flex; align-items: center; gap: 6px;
  margin: 4px 14px 10px;
  padding: 6px 10px;
  border-radius: var(--border-radius-md);
  border: 0.5px dashed var(--color-border-secondary);
  background: transparent;
  color: var(--color-text-tertiary);
  cursor: pointer; font-size: 12px; width: calc(100% - 28px);
}
.add-version-btn:hover {
  border-color: var(--color-border-primary);
  color: var(--color-text-secondary);
}
```

---

### AddStrategyModal.svelte

#### Три вкладки

```typescript
type ModalTab = 'pine_script' | 'text' | 'new_version'
let activeTab: ModalTab = $state('pine_script')
```

#### Общие стили модального окна

```css
.modal-overlay {
  position: fixed; inset: 0;
  background: rgba(0,0,0,0.4);
  display: flex; align-items: center; justify-content: center;
  z-index: 100;
}
.modal {
  background: var(--color-background-primary);
  border-radius: var(--border-radius-lg);
  border: 0.5px solid var(--color-border-tertiary);
  width: 520px; max-height: 80vh;
  display: flex; flex-direction: column;
  overflow: hidden;
}
.modal-header {
  padding: 14px 16px;
  border-bottom: 0.5px solid var(--color-border-tertiary);
  display: flex; align-items: center; justify-content: space-between;
}
.modal-tabs {
  display: flex;
  border-bottom: 0.5px solid var(--color-border-tertiary);
}
.modal-tab {
  flex: 1; padding: 8px;
  font-size: 12px; border: none; background: transparent;
  cursor: pointer; color: var(--color-text-secondary);
  border-bottom: 2px solid transparent;
}
.modal-tab.active {
  color: var(--color-text-primary);
  font-weight: 500;
  border-bottom-color: var(--color-text-primary);
}
.modal-body  { padding: 14px 16px; flex: 1; overflow-y: auto; display: flex; flex-direction: column; gap: 10px; }
.modal-footer {
  padding: 10px 16px;
  border-top: 0.5px solid var(--color-border-tertiary);
  display: flex; gap: 8px; justify-content: flex-end;
}
```

#### Строка провайдеров ИИ

```svelte
<!-- Показывает активный провайдер каскада -->
<div class="provider-row">
  <i class="ti ti-sparkles"></i>
  <span>Конвертирует:</span>
  <span class="provider-badge" class:active={currentProvider === 'gemini'}>Gemini Flash</span>
  <span class="provider-badge" class:active={currentProvider === 'groq'}>Groq</span>
  <span class="provider-badge" class:active={currentProvider === 'claude'}>Claude</span>
</div>
```

```css
.provider-row {
  display: flex; align-items: center; gap: 6px;
  font-size: 11px; color: var(--color-text-secondary);
}
.provider-badge {
  font-size: 10px; padding: 2px 8px;
  border-radius: 20px;
  background: var(--color-background-secondary);
  border: 0.5px solid var(--color-border-secondary);
  color: var(--color-text-secondary);
}
.provider-badge.active {
  background: var(--color-background-info);
  color: var(--color-text-info);
  border-color: var(--color-border-info);
}
```

#### Логика конвертации

```svelte
<script lang="ts">
  let converting = $state(false)
  let result: { lua: string; report: string } | null = $state(null)

  async function convert() {
    converting = true
    result = null
    try {
      result = await invoke<{ lua: string; report: string }>('convert_strategy', {
        pineCode:  pineInput,
        name:      strategyName,
        version:   versionName,
      })
    } finally {
      converting = false
    }
  }

  async function save() {
    if (!result) return
    await invoke('save_strategy_version', {
      name:       strategyName,
      version:    versionName,
      sourcePine: pineInput,
      luaCode:    result.lua,
      report:     result.report,
    })
    closeModal()
    refreshStrategies()
  }
</script>

<!-- После конвертации показываем результат -->
{#if result}
  <div class="result-section">
    <div class="result-label">Lua код</div>
    <textarea class="code-preview" readonly>{result.lua}</textarea>
    <div class="result-label">Отчёт совместимости</div>
    <div class="compat-report">{result.report}</div>
  </div>
{/if}
```

---

### ApiKeysSettings.svelte

```typescript
interface ApiKeys {
  gemini_key: string
  groq_key:   string
  claude_key: string
}

// Tauri команды — ключи хранятся в системном хранилище ОС
const keys = await invoke<ApiKeys>('get_api_keys')
await invoke('save_api_keys', { keys })
```

```svelte
<div class="api-keys-form">
  <div class="api-note">
    Ключи опциональны. Без них используется бесплатный каскад Gemini → Groq.
    Личный ключ увеличивает лимиты и убирает использование данных для обучения.
  </div>

  {#each providers as p}
    <div class="key-field">
      <label>{p.label}</label>
      <div class="key-input-row">
        <input type="password" bind:value={keys[p.key]} placeholder={p.placeholder} />
        <a href={p.url} target="_blank" class="get-key-link">Получить ключ →</a>
      </div>
    </div>
  {/each}

  <button class="save-btn" onclick={saveKeys}>Сохранить</button>
</div>
```

---

### Инварианты UI настроек

1. Настройки открываются поверх основного экрана — topbar остаётся виден
2. При переходе между разделами навигации состояние не сбрасывается
3. Кнопка «Обновить все тикеры» блокируется во время выполнения, показывает прогресс из stdout python-скрипта
4. После конвертации стратегии сначала показывается превью Lua и отчёт — пользователь подтверждает кнопкой «Сохранить»
5. API ключи никогда не показываются в логах и EventStore
6. Версия стратегии помечается как активная только явно — кнопкой «сделать активной» или при нажатии «запустить»
7. Удаление версии требует подтверждения если это единственная версия стратегии
