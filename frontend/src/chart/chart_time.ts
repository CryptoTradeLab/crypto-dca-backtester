// chart_time.ts — конвертация timestamp и подгонка шкалы времени

import type { IChartApi, UTCTimestamp } from 'lightweight-charts'

/// ms или sec → UTCTimestamp для Lightweight Charts
export function toChartTime(ts: number): UTCTimestamp {
  if (ts < 1e12) {
    return Math.floor(ts) as UTCTimestamp
  }
  return Math.floor(ts / 1000) as UTCTimestamp
}

/// Растянуть график на весь диапазон данных
export function fitTimeRange(
  chart: IChartApi,
  data: { time: UTCTimestamp }[],
): void {
  if (data.length === 0) return
  try {
    chart.timeScale().setVisibleRange({
      from: data[0].time,
      to: data[data.length - 1].time,
    })
  } catch {
    chart.timeScale().fitContent()
  }
}

/// Показать последние N баров (принцип TradingView Auto)
export function focusVisibleBarsAtEnd(
  chart: IChartApi,
  data: { time: UTCTimestamp }[],
  barCount = 300,
): void {
  if (data.length === 0) return
  const last = data.length - 1
  const from = Math.max(0, last - barCount + 1)
  try {
    chart.timeScale().setVisibleLogicalRange({ from, to: last + 0.5 })
  } catch {
    chart.timeScale().fitContent()
  }
}
