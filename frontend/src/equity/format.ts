/// Форматирование даты/значений для графиков equity и risk panel

import type { EquityPoint } from '../services/core_client'
import { toChartTime } from '../chart/chart_time'

export function formatChartDate(timeSec: number): string {
  return new Date(timeSec * 1000).toLocaleDateString('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    year: 'numeric',
  })
}

export function formatEquityValue(value: number): string {
  return value.toLocaleString('ru-RU', {
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  })
}

export function formatDrawdownValue(value: number): string {
  return `-${value.toFixed(2)}%`
}

export function formatExposureValue(value: number): string {
  return `${value.toFixed(1)}%`
}

function nearestPoint(curve: EquityPoint[], timeSec: number): EquityPoint | null {
  if (curve.length === 0) return null
  let best: EquityPoint | null = null
  let bestDelta = Infinity
  for (const p of curve) {
    const t = toChartTime(p.timestamp) as number
    const delta = Math.abs(t - timeSec)
    if (delta < bestDelta) {
      bestDelta = delta
      best = p
    }
  }
  return best
}

/// Значение equity или drawdown в точке времени (сек)
export function valueAtTime(
  curve: EquityPoint[],
  timeSec: number,
  field: 'equity' | 'drawdown_pct',
): number | null {
  const best = nearestPoint(curve, timeSec)
  if (!best) return null
  return field === 'equity' ? best.equity : best.drawdown_pct
}

export function hoverInfoAtTime(
  curve: EquityPoint[],
  timeSec: number | null | undefined,
  field: 'equity' | 'drawdown_pct',
): { date: string; value: string } | null {
  if (timeSec == null || curve.length === 0) return null
  const raw = valueAtTime(curve, timeSec, field)
  if (raw == null) return null
  return {
    date: formatChartDate(timeSec),
    value: field === 'equity'
      ? `${formatEquityValue(raw)} USDT`
      : formatDrawdownValue(raw),
  }
}

export function exposureHoverAtTime(
  curve: EquityPoint[],
  timeSec: number | null | undefined,
): { date: string; value: string } | null {
  if (timeSec == null || curve.length === 0) return null
  const best = nearestPoint(curve, timeSec)
  if (!best) return null
  return {
    date: formatChartDate(timeSec),
    value: formatExposureValue(best.exposure_pct ?? 0),
  }
}
