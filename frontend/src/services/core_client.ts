import { getExchange, type Exchange } from './exchange'
// core_client.ts — типизированная обёртка над Tauri IPC
//
// Все обращения к Rust-ядру идут через этот файл.
// Фронтенд-компоненты импортируют функции отсюда,
// не вызывают invoke() напрямую.

import { invoke } from '@tauri-apps/api/core'

// ─── Типы (зеркало types.rs) ─────────────────────────────────────────────────

export interface Candle {
  symbol: string
  open_time: number
  open: number
  high: number
  low: number
  close: number
  volume: number
}

export interface TradeMarker {
  timestamp: number
  price: number
  side: 'Buy' | 'Sell'
  quantity: number
  label: string | null
}

export interface EquityPoint {
  timestamp: number
  equity: number
  drawdown_pct: number
  exposure_pct?: number  // cost basis / equity цикла × 100
}

export interface BacktestMetrics {
  total_return_pct: number
  total_realized_pnl: number
  total_commission: number
  total_funding: number
  max_drawdown_pct: number
  max_dd_duration_ms: number
  sharpe_ratio: number
  sortino_ratio: number
  total_trades: number
  winning_trades: number
  losing_trades: number
  win_rate_pct: number
  profit_factor: number
  avg_win_usdt: number
  avg_loss_usdt: number
  avg_trade_duration_min: number
  max_trade_duration_min: number
  start_time: number
  end_time: number
  initial_balance: number
  final_equity: number
}

export interface Fill {
  order_id: string
  symbol: string
  side: 'Buy' | 'Sell'
  fill_price: number
  quantity: number
  commission: number
  filled_at: number
  label: string | null
}

export interface BacktestResult {
  metrics: BacktestMetrics
  equity_curve: EquityPoint[]
  trade_markers: TradeMarker[]
  fills: Fill[]
  /** Счёт ликвидирован — прогон остановлен, equity = 0 */
  liquidated?: boolean
  /** Прогон прерван фильтром max drawdown (оптимизатор) */
  aborted_by_drawdown?: boolean
  /** Диагностика: откуда взяты свечи ("memory" = кэш графика, "disk" = диск) */
  debug_data_source?: string
  /** Диагностика: сколько свечей было в загруженном сторе */
  debug_store_candles?: number
  /** Диагностика: сколько свечей попало в диапазон бэктеста */
  debug_range_candles?: number
  /**
   * Помесячная доходность (в %), рассчитана на бэкенде по ПОЛНОЙ кривой эквити.
   * Используется таблицей MonthlyReturns вместо пересчёта из сжатой кривой.
   */
  monthly_returns?: MonthlyReturnYear[]
}

/** Помесячная доходность за один год (в % целыми числами). */
export interface MonthlyReturnYear {
  year: number
  /** 12 значений: доходность месяца в % или null, если нет данных */
  months: (number | null)[]
  /** Итог за год в % или null */
  year_total: number | null
}

export interface RsiFilterConfig {
  enabled: boolean
  length: number
  source: 'close' | 'ohlc4'
  long_threshold: number
  short_threshold: number
}

export interface PumpFilterConfig {
  enabled: boolean
  pump_window_hours: number
  pump_threshold_pct: number
  pause_hours: number
}

export interface SmaFilterConfig {
  enabled: boolean
  length: number
  shift_pct: number
}

export type StrategyTypeKind = 'original' | 'with_filters'

export interface GridBotStrategyBlock {
  type: 'GridBot'
  direction: 'Long' | 'Short'
  base_order_pct: number
  take_profit_pct: number
  max_so: number
  so_step_pct: number
  so_volume_scale: number
  so_step_scale: number
}

export interface GridBotConfig {
  symbol: string
  initial_balance: number
  commission_pct: number
  leverage: number
  start_time: number
  end_time: number
  strategy_type?: StrategyTypeKind
  rsi_filter?: RsiFilterConfig
  pump_filter?: PumpFilterConfig
  sma_filter?: SmaFilterConfig
  /** Таймфрейм прогона для GridBot в минутах (1 = M1, 5 = 5m, 15 = 15m...).
   *  Не задан = сырой M1. Позволяет считать GridBot на агрегированных
   *  барах — радикально быстрее на длинных диапазонах. */
grid_timeframe?: number
  /** Таймфрейм прогона для GridBot в миллисекундах (для прямой передачи в Rust).
   *  Дублирует grid_timeframe, заполняется формой. */
  grid_timeframe_ms?: number | null
  strategy: GridBotStrategyBlock
}

export interface CandleRequest {
  symbol: string
  from_ts: number
  to_ts: number
  /** Длина бара в мс. Ядро само агрегирует M1 в бары (60000 = M1). */
  interval_ms: number
}

export interface TickerStatus {
  symbol: string
  first_candle: string
  last_candle: string
  size_mb: number
  candle_count: number
  status: 'ok' | 'stale' | 'missing'
}

// ─── API функции ─────────────────────────────────────────────────────────────

/// Получить список доступных символов
export async function getSymbols(exchange = getExchange()): Promise<string[]> {
  return invoke<string[]>('get_symbols', { exchange })
}

export function getSymbolStatus(symbol: string, exchange = getExchange()): Promise<TickerStatus | null> {
  return invoke<TickerStatus | null>('get_symbol_status', { symbol, exchange })
}

export interface InstrumentInfo {
  tick_size: string
  quantity_step: string
  min_quantity: string
  min_notional: string | null
}

export function getInstrumentInfo(symbol: string, exchange = getExchange()): Promise<InstrumentInfo> {
  return invoke<InstrumentInfo>('get_instrument_info', { symbol, exchange })
}

/// Получить свечи для графика.
/// interval_ms передаётся ядру — оно само агрегирует M1 в бары нужного ТФ
/// и отдаёт готовые бары (не сырые M1), что радикально ускоряет смену ТФ.
export async function getCandles(req: CandleRequest): Promise<Candle[]> {
  const resp = await invoke<{ candles: Candle[]; total_count: number }>('get_candles', {
    request: { ...req, exchange: getExchange() },
  })
  return resp.candles
}

/// Запустить бэктест
export async function runBacktest(
  config: GridBotConfig,
  useCache = false,
): Promise<BacktestResult> {
  const ipcStarted = performance.now()
  const result = await invoke<BacktestResult>('run_backtest', { config, useCache, exchange: getExchange() })
  const ipcMs = performance.now() - ipcStarted
  // Диагностика производительности: откуда взяты свечи и сколько их считалось.
  console.log(
    `[БЭКТЕСТ] источник=${result.debug_data_source} | стор=${result.debug_store_candles} свечей | в диапазоне=${result.debug_range_candles} свечей | сделок=${result.metrics.total_trades} | ВРЕМЯ IPC (Rust+передача)=${ipcMs.toFixed(0)} мс`,
  )
  return result
}

/// Экспорт fills в CSV (папка exports/ в корне проекта)
export async function exportFillsCsv(symbol: string, fills: Fill[]): Promise<string> {
  return invoke<string>('export_fills_csv', { request: { symbol, fills } })
}

/// Статус каждого тикера в data/ рядом с exe
export async function getTickerStatuses(exchange = getExchange()): Promise<TickerStatus[]> {
  return invoke<TickerStatus[]>('get_ticker_statuses', { exchange })
}

/// Выполнить операцию с барами одного символа.
/// command: 'update' | 'add' | 'check'
/// fromDate: 'YYYY-MM-DD' — стартовая дата для команды 'add' (необязательно)
export async function downloadSymbol(
  symbol: string,
  command: 'update' | 'add' | 'check',
  fromDate?: string | null,
  toDate?: string | null,
  exchange: Exchange = getExchange(),
): Promise<void> {
  await invoke('download_symbol', { exchange, symbol, command, fromDate: fromDate ?? null, toDate: toDate ?? null })
}

export async function getPricePathPct(): Promise<number> {
  return invoke<number>('get_price_path_pct')
}

export async function savePricePathPct(pct: number): Promise<void> {
  await invoke('save_price_path_pct', { pct })
}

export async function getTickerBlacklist(): Promise<string[]> {
  return invoke<string[]>('get_ticker_blacklist')
}

export async function addTickerBlacklist(symbol: string): Promise<string[]> {
  return invoke<string[]>('add_ticker_blacklist', { symbol })
}

export async function removeTickerBlacklist(symbol: string): Promise<string[]> {
  return invoke<string[]>('remove_ticker_blacklist', { symbol })
}

// ─── Вспомогательные утилиты ─────────────────────────────────────────────────

/// Конвертировать дату в timestamp ms
export function dateToTs(dateStr: string): number {
  return new Date(dateStr).getTime()
}

/// Конвертировать timestamp ms в строку даты YYYY-MM-DD
export function tsToDate(ts: number): string {
  return new Date(ts).toISOString().split('T')[0]
}

/// Форматировать число с двумя знаками после запятой
export function fmt2(n: number): string {
  return n.toFixed(2)
}

/// Форматировать число с четырьмя знаками после запятой
/// (цена/комиссия в таблице сделок — для низкобюджетных пар).
export function fmt4(n: number): string {
  return n.toFixed(4)
}

/// Форматировать процент со знаком
export function fmtPct(n: number): string {
  return (n >= 0 ? '+' : '') + n.toFixed(2) + '%'
}

/// Форматировать profit factor (макс. 99)
export function fmtProfitFactor(n: number): string {
  if (!Number.isFinite(n) || n >= 99) return '99.00'
  return n.toFixed(2)
}

/// Форматировать USDT
export function fmtUsdt(n: number): string {
  return n.toLocaleString('ru-RU', { minimumFractionDigits: 2, maximumFractionDigits: 2 }) + ' USDT'
}
