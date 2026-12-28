// ui_prefs.ts — сохранение последних настроек графика между запусками

import type { ChartTimeframe } from '../chart/data_provider'

const STORAGE_KEY = 'backtester.ui_prefs'

export interface UiPrefs {
  symbol: string
  timeframe: ChartTimeframe
  chartStart: number
  chartEnd: number
  visibleFrom?: number
  visibleTo?: number
}

export function loadUiPrefs(): Partial<UiPrefs> | null {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return null
    return JSON.parse(raw) as Partial<UiPrefs>
  } catch {
    return null
  }
}

export function saveUiPrefs(prefs: UiPrefs): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(prefs))
  } catch {
    // ignore quota / private mode
  }
}

export function patchUiPrefs(partial: Partial<UiPrefs>): void {
  const prev = loadUiPrefs() ?? {}
  saveUiPrefs({
    symbol: prev.symbol ?? 'HYPEUSDT',
    timeframe: (prev.timeframe as ChartTimeframe) ?? '15m',
    chartStart: prev.chartStart ?? 0,
    chartEnd: prev.chartEnd ?? Date.now(),
    ...partial,
  })
}

export function saveVisibleRange(from: number, to: number): void {
  patchUiPrefs({ visibleFrom: from, visibleTo: to })
}
