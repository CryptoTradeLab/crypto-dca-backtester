import { getExchange, type Exchange } from '../services/exchange'
// optimizer_client.ts — типы и IPC для оптимизатора параметров

import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { RsiFilterConfig, SmaFilterConfig, PumpFilterConfig } from '../services/core_client'

export type OptimizationTarget =
  | 'MaxSharpe'
  | 'MaxReturn'
  | 'MinDrawdown'
  | 'Balanced'

export type ParamRange = [number, number, number]

export interface OptimizerConfigMarketFilter {
  min_volume: number
  max_volume: number
  top_n: number
  mode: 'standard' | 'copy' | 'both'
}

export interface OptimizerConfig {
  exchange?: Exchange
  symbol: string
  initial_balance: number
  commission_pct: number
  leverage: number
  start_time: number
  end_time: number
  target: OptimizationTarget
  max_dd_limit?: number | null
  top_k_cache?: number
  save_full_result?: boolean
  universe_run_id?: string
  strategy_type?: 'original' | 'with_filters'
  param_grid: {
    take_profit_pct: ParamRange
    so_step_pct: ParamRange
    so_volume_scale: ParamRange
    so_step_scale: ParamRange
    max_so: ParamRange
    base_order_pct: ParamRange
  }
  /** Фильтры RSI/SMA/Pump (используются при strategy_type = with_filters) */
  rsi_filter?: RsiFilterConfig
  sma_filter?: SmaFilterConfig
  pump_filter?: PumpFilterConfig
  /** Рыночный фильтр, с которым запускалась групповая (Multi) оптимизация. */
  market_filter?: OptimizerConfigMarketFilter
  /** Ликвидность тикера (Multi): место в рейтинге CoinGecko и медианный оборот Bybit за 30 дн. */
  liquidity?: { rank: number | null; volume: number }
}

export interface OptimizationPointConfig {
  take_profit_pct: number
  so_step_pct: number
  so_volume_scale: number
  so_step_scale: number
  max_so: number
  base_order_pct: number
  leverage: number
}

export interface OptimizationPoint {
  config: OptimizationPointConfig
  metrics: BacktestMetrics
  score: number
  rank: number
  /** Quality Score (0..100), нормализован по набору текущего прогона.
   * Отсутствует в старых записях истории. */
  quality_score?: number
}

export interface OptimizationResult {
  points: OptimizationPoint[]
  best: OptimizationPoint
  total_runs: number
  elapsed_ms: number
  cancelled?: boolean
}

export interface OptimizerProgress {
  completed: number
  total: number
}

/** Подсчёт числа значений в линейном диапазоне [from, to] с шагом step. */
export function countCombinations(from: unknown, to: unknown, step: unknown): number {
  if (from === '' || to === '' || step === '' || from == null || to == null || step == null) {
    return 0
  }
  let f = Number(from)
  let t = Number(to)
  const s = Math.abs(Number(step))
  if (!Number.isFinite(f) || !Number.isFinite(t) || !Number.isFinite(s) || s <= 0) return 0
  if (f > t) {
    ;[f, t] = [t, f]
  }
  const eps = Math.max(1e-9, s * 1e-9)
  const raw = (t - f) / s
  const n = Math.floor(raw + eps) + 1
  return n > 0 ? n : 0
}

/** Прервать текущую оптимизацию. */
export async function stopOptimizer(): Promise<void> {
  await invoke('stop_optimizer')
}

/** Запустить оптимизацию на Rust-ядре (Tauri IPC). */
export async function runOptimizer(
  config: OptimizerConfig,
  onProgress?: (progress: OptimizerProgress) => void,
): Promise<OptimizationResult> {
  const unlisten = onProgress
    ? await listen<OptimizerProgress>('optimizer-progress', (event) => {
        onProgress(event.payload)
      })
    : null

  try {
    return await invoke<OptimizationResult>('run_optimizer', { config: { ...config, exchange: config.exchange ?? getExchange() } })
  } finally {
    if (unlisten) {
      await unlisten()
    }
  }
}

/** Экспорт одной точки оптимизации в config_export.yaml (LiveBot). */
export async function exportLiveConfig(req: {
  strategy: 'grid'
  symbol: string
  leverage: number
  take_profit_pct: number
  so_step_pct: number
  so_volume_scale: number
  so_step_scale: number
  max_so: number
  base_order_pct: number
}): Promise<string> {
  return await invoke<string>('export_live_config', { req })
}
