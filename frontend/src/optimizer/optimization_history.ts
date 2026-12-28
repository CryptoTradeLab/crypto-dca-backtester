// optimization_history.ts — сохранение и загрузка истории прогонов оптимизатора

import { invoke } from '@tauri-apps/api/core'

import {
  countCombinations,
  type OptimizationResult,
  type OptimizerConfig,
} from './optimizer_client'

const DEFAULT_SAVED_POINTS = 100
const LEGACY_STORAGE_KEY = 'backtester.optimizer_history'

export interface OptimizationHistoryEntry {
  id: string
  runAt: number
  symbol: string
  startTime: number
  endTime: number
  totalCombinations: number
  tableCount: number
  totalRuns: number
  elapsedMs: number
  cancelled?: boolean
  savedFullResult?: boolean
  config: OptimizerConfig
  result?: OptimizationResult
}

interface OptimizationHistoryDto {
  id: string
  run_at: number
  symbol: string
  start_time: number
  end_time: number
  total_combinations: number
  table_count: number
  total_runs: number
  elapsed_ms: number
  cancelled?: boolean
  saved_full_result?: boolean
  config: OptimizerConfig
  result: OptimizationResult
}

/** Число комбинаций в сетке параметров. */
export function totalCombinationsFromConfig(config: OptimizerConfig): number {
  const g = config.param_grid
  return (
    countCombinations(g.take_profit_pct[0], g.take_profit_pct[1], g.take_profit_pct[2]) *
    countCombinations(g.base_order_pct[0], g.base_order_pct[1], g.base_order_pct[2]) *
    countCombinations(g.max_so[0], g.max_so[1], g.max_so[2]) *
    countCombinations(g.so_step_pct[0], g.so_step_pct[1], g.so_step_pct[2]) *
    countCombinations(g.so_volume_scale[0], g.so_volume_scale[1], g.so_volume_scale[2]) *
    countCombinations(g.so_step_scale[0], g.so_step_scale[1], g.so_step_scale[2])
  )
}

/** Создать запись истории из завершённого прогона. */
export function createHistoryEntry(
  config: OptimizerConfig,
  result: OptimizationResult,
  saveFullResult = false,
): OptimizationHistoryEntry {
  const savedResult = saveFullResult
    ? result
    : {
        ...result,
        points: result.points.slice(0, DEFAULT_SAVED_POINTS),
      }

  return {
    id: `${Date.now()}-${Math.random().toString(36).slice(2, 9)}`,
    runAt: Date.now(),
    symbol: config.symbol,
    startTime: config.start_time,
    endTime: config.end_time,
    totalCombinations: totalCombinationsFromConfig(config),
    tableCount: result.points.length,
    totalRuns: result.total_runs,
    elapsedMs: result.elapsed_ms,
    cancelled: result.cancelled,
    savedFullResult: saveFullResult,
    config,
    result: savedResult,
  }
}

// ─── Миграция старых записей (до появления поля take_profit_pct) ───────────
// Оптимизации, сохранённые ДО добавления TP, не содержат поле
// `take_profit_pct` ни в сетке параметров, ни в точках результата. Без него
// таблица роняет рендер (`undefined.toFixed(...)`), а Svelte 5 замораживает
// всю реактивность правой панели. Доходим значения до безопасных умолчаний.

type Range = [number, number, number]

const DEFAULT_TP_RANGE: Range = [0, 0, 0.5]

function ensureGridParamGrid(config: OptimizerConfig): void {
  if (!config.param_grid) {
    config.param_grid = {
      take_profit_pct: [...DEFAULT_TP_RANGE],
      so_step_pct: [1, 1, 0.5],
      so_volume_scale: [1.3, 1.3, 0.1],
      so_step_scale: [1.1, 1.1, 0.1],
      max_so: [20, 20, 5],
      base_order_pct: [5, 5, 1],
    }
    return
  }
  const g = config.param_grid
  if (g.take_profit_pct == null) g.take_profit_pct = [...DEFAULT_TP_RANGE]
  if (g.base_order_pct == null) g.base_order_pct = [5, 5, 1]
  if (g.max_so == null) g.max_so = [20, 20, 5]
  if (g.so_step_pct == null) g.so_step_pct = [1, 1, 0.5]
  if (g.so_volume_scale == null) g.so_volume_scale = [1.3, 1.3, 0.1]
  if (g.so_step_scale == null) g.so_step_scale = [1.1, 1.1, 0.1]
}

function ensurePointConfig(point: OptimizationPoint): void {
  if (!point.config) {
    point.config = {
      take_profit_pct: 0,
      so_step_pct: 1,
      so_volume_scale: 1.3,
      so_step_scale: 1.1,
      max_so: 20,
      base_order_pct: 5,
    }
    return
  }
  const c = point.config
  if (c.take_profit_pct == null) c.take_profit_pct = 0
  if (c.base_order_pct == null) c.base_order_pct = 5
  if (c.max_so == null) c.max_so = 20
  if (c.so_step_pct == null) c.so_step_pct = 1
  if (c.so_volume_scale == null) c.so_volume_scale = 1.3
  if (c.so_step_scale == null) c.so_step_scale = 1.1
}

function migrateEntry(entry: OptimizationHistoryEntry): OptimizationHistoryEntry {
  ensureGridParamGrid(entry.config)
  if (entry.result?.points) {
    for (const p of entry.result.points) ensurePointConfig(p)
    if (entry.result.best) ensurePointConfig(entry.result.best)
    ensureQualityScores(entry.result)
  }
  return entry
}

// ─── Backfill Quality Score для старых записей истории ─────────────────────
// Поле `quality_score` появилось в новых прогонах. Старые записи его не
// содержат, но QS полностью восстанавливается из сохранённых метрик
// (PnL / PF / MaxDD) теми же формулами, что в Rust-ядре
// (core/src/optimizer/metrics.rs). Записи с уже заполненным QS не меняются.

const PF_ANCHORS: [number, number][] = [
  [0.5, 0], [1.0, 15], [1.2, 30], [1.5, 45], [2.0, 65], [3.0, 85], [5.0, 95], [10.0, 99],
]

const DD_ANCHORS: [number, number][] = [
  [0, 98], [5, 95], [10, 92], [20, 85], [30, 70], [40, 50], [50, 25], [60, 5], [100, 0],
]

function piecewiseScore(value: number, anchors: [number, number][]): number {
  if (value <= anchors[0][0]) return anchors[0][1]
  if (value >= anchors[anchors.length - 1][0]) return anchors[anchors.length - 1][1]
  for (let i = 1; i < anchors.length; i++) {
    const [x0, y0] = anchors[i - 1]
    const [x1, y1] = anchors[i]
    if (value <= x1) return y0 + ((value - x0) / (x1 - x0)) * (y1 - y0)
  }
  return anchors[anchors.length - 1][1]
}

function pfScore(pf: number): number {
  if (Number.isNaN(pf)) return 0
  if (!Number.isFinite(pf)) return 99
  return piecewiseScore(pf, PF_ANCHORS)
}

function ddScore(dd: number): number {
  if (!Number.isFinite(dd)) return 0
  return piecewiseScore(Math.max(dd, 0), DD_ANCHORS)
}

function percentilePnlScores(pnl: number[]): number[] {
  const finite = pnl.filter((v) => Number.isFinite(v)).sort((a, b) => a - b)
  const m = finite.length
  if (m === 0) return pnl.map(() => 0)
  return pnl.map((v) => {
    if (!Number.isFinite(v)) return 0
    if (m === 1) return 50
    let lo = 0
    let hi = 0
    for (const x of finite) {
      if (x < v) lo += 1
      if (x <= v) hi += 1
    }
    const mid = (lo + hi) / 2 - 0.5
    return (mid / (m - 1)) * 100
  })
}

function ensureQualityScores(result: OptimizationResult): void {
  const points = result.points
  if (!points || points.length === 0) return
  if (points.every((p) => p.quality_score != null)) return

  const pnl = points.map((p) => {
    const v = p.metrics?.total_return_pct
    return typeof v === 'number' ? v : NaN
  })
  const pnlScores = percentilePnlScores(pnl)

  for (let i = 0; i < points.length; i++) {
    const p = points[i]
    if (p.quality_score == null) {
      const m = p.metrics
      const ps = pnlScores[i]
      const fs = pfScore(typeof m?.profit_factor === 'number' ? m.profit_factor : NaN)
      const ds = ddScore(typeof m?.max_drawdown_pct === 'number' ? m.max_drawdown_pct : NaN)
      p.quality_score = 0.45 * ps + 0.3 * fs + 0.25 * ds
    }
  }
  if (result.best && result.best.quality_score == null) {
    const m = result.best.metrics
    const fs = pfScore(typeof m?.profit_factor === 'number' ? m.profit_factor : NaN)
    const ds = ddScore(typeof m?.max_drawdown_pct === 'number' ? m.max_drawdown_pct : NaN)
    result.best.quality_score = 0.45 * 100 + 0.3 * fs + 0.25 * ds
  }
}

function fromDto(dto: OptimizationHistoryDto): OptimizationHistoryEntry {
  return migrateEntry({
    id: dto.id,
    runAt: dto.run_at,
    symbol: dto.symbol,
    startTime: dto.start_time,
    endTime: dto.end_time,
    totalCombinations: dto.total_combinations,
    tableCount: dto.table_count,
    totalRuns: dto.total_runs,
    elapsedMs: dto.elapsed_ms,
    cancelled: dto.cancelled,
    savedFullResult: dto.saved_full_result,
    config: dto.config,
    result: dto.result,
  })
}

function toSaveRequest(entry: OptimizationHistoryEntry) {
  if (!entry.result) {
    throw new Error('Нельзя сохранить историю оптимизации без результата')
  }

  return {
    id: entry.id,
    run_at: entry.runAt,
    symbol: entry.symbol,
    start_time: entry.startTime,
    end_time: entry.endTime,
    total_combinations: entry.totalCombinations,
    table_count: entry.tableCount,
    total_runs: entry.totalRuns,
    elapsed_ms: entry.elapsedMs,
    cancelled: Boolean(entry.cancelled),
    saved_full_result: Boolean(entry.savedFullResult),
    config: entry.config,
    result: entry.result,
  }
}

export async function loadOptimizationHistory(): Promise<OptimizationHistoryEntry[]> {
  const rows = await invoke<OptimizationHistoryDto[]>('list_optimization_history')
  let entries = rows.map(fromDto)
  const legacyEntries = loadLegacyOptimizationHistory()

  if (legacyEntries.length > 0) {
    const existing = new Set(entries.map((e) => e.id))
    const missing = legacyEntries.filter((e) => !existing.has(e.id) && e.result)
    for (const entry of missing) {
      try {
        entry.savedFullResult = true
        await invoke('save_optimization_history', { request: toSaveRequest(entry) })
      } catch {
        // Не блокируем запуск приложения, если старая запись слишком большая или повреждена.
      }
    }

    if (missing.length > 0) {
      const refreshed = await invoke<OptimizationHistoryDto[]>('list_optimization_history')
      entries = refreshed.map(fromDto)
    }
  }

  return entries
}

function loadLegacyOptimizationHistory(): OptimizationHistoryEntry[] {
  try {
    const raw = localStorage.getItem(LEGACY_STORAGE_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw) as OptimizationHistoryEntry[]
    return Array.isArray(parsed) ? parsed : []
  } catch {
    return []
  }
}

/** Удалить запись из истории по id. */
export async function deleteOptimizationHistoryEntry(
  id: string,
  entries: OptimizationHistoryEntry[],
): Promise<OptimizationHistoryEntry[]> {
  await invoke('delete_optimization_history', { id })
  return entries.filter((e) => e.id !== id)
}

/** Добавить запись в начало истории (новые сверху). */
export async function appendOptimizationHistory(
  entry: OptimizationHistoryEntry,
  entries: OptimizationHistoryEntry[],
): Promise<OptimizationHistoryEntry[]> {
  await invoke('save_optimization_history', { request: toSaveRequest(entry) })
  return [entry, ...entries.filter((e) => e.id !== entry.id)]
}
