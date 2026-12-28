// data_provider.ts — загрузка свечей для Lightweight Charts
//
// Запрашивает у Rust бары нужного таймфрейма (агрегация в ядре).

import { getCandles, type Candle } from '../services/core_client'
import type { CandlestickData, UTCTimestamp } from 'lightweight-charts'
import { toChartTime } from './chart_time'

export type ChartTimeframe = '1m' | '5m' | '15m' | '1h' | '4h' | '1D'

export const TF_MS: Record<ChartTimeframe, number> = {
  '1m': 60_000,
  '5m': 5 * 60_000,
  '15m': 15 * 60_000,
  '1h': 60 * 60_000,
  '4h': 4 * 60 * 60_000,
  '1D': 24 * 60 * 60_000,
}

/// Преобразовать Candle из Rust в формат Lightweight Charts
export function candleToBar(c: Candle): CandlestickData<UTCTimestamp> {
  return {
    time: toChartTime(c.open_time),
    open: c.open,
    high: c.high,
    low: c.low,
    close: c.close,
  }
}

/// Убрать дубликаты времени, оставить последнюю свечу в bucket
function dedupeBars(bars: CandlestickData<UTCTimestamp>[]): CandlestickData<UTCTimestamp>[] {
  const byTime = new Map<number, CandlestickData<UTCTimestamp>>()
  for (const bar of bars) {
    byTime.set(bar.time as number, bar)
  }
  return [...byTime.values()].sort((a, b) => (a.time as number) - (b.time as number))
}

/// Выровнять timestamp сделки к open_time свечи на выбранном TF
export function alignMarkerToBar(tsMs: number, timeframe: ChartTimeframe): UTCTimestamp {
  const ms = tsMs < 1e12 ? tsMs * 1000 : tsMs
  const intervalMs = TF_MS[timeframe]
  return toChartTime(Math.floor(ms / intervalMs) * intervalMs)
}

/// Найти доступный диапазон свечей для символа (для первого запуска)
export async function probeChartRange(
  symbol: string,
): Promise<{ from: number; to: number } | null> {
  const now = Date.now()
  const spans = [90, 365, 730, 3650].map((d) => d * 86_400_000)

  for (const span of spans) {
    try {
      const raw = await getCandles({ symbol, from_ts: now - span, to_ts: now, interval_ms: 60_000 })
      if (raw.length > 0) {
        return {
          from: raw[0].open_time,
          to: raw[raw.length - 1].open_time,
        }
      }
    } catch {
      // пробуем более широкий диапазон
    }
  }
  return null
}

/// Загрузить свечи за период [from_ts, to_ts] (миллисекунды).
///
/// Агрегация в бары нужного таймфрейма выполняется в ядре (Rust) — здесь мы
/// только передаём interval_ms и преобразуем готовые бары в формат графика.
export async function fetchCandles(
  symbol: string,
  from_ts: number,
  to_ts: number,
  timeframe: ChartTimeframe = '1m',
): Promise<CandlestickData<UTCTimestamp>[]> {
  const intervalMs = TF_MS[timeframe]
  const bars = await getCandles({ symbol, from_ts, to_ts, interval_ms: intervalMs })
  return dedupeBars(bars.map(candleToBar))
}
